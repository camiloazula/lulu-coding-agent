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
use agent::turn::detail::{DetailRow, PieceTone};
use agent::turn::trace::{
    Fact, FactTone, NodeKind, PageRead, PageTab, SentWith, Share, TraceTurn, Track, TurnStatus,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::drawn_step::DrawnStep;
use super::sections::{self, PaneSection};
use super::StepKey;
use crate::conversation::Conversation;
use crate::icons::TraceNodeKind;
use crate::theme::{highlight_theme, space, text_width, Colour, TextRole, Tokens, Type as _};
use crate::views::transcript::{DiffBlock, DiffRow};
use crate::views::{SessionView, TraceState};

/// How many turns' traces the pane keeps read ([`PageReads::trace_turn`]).
const TRACED: usize = 2;

/// A call a page lists: a row that opens its step.
#[derive(Clone)]
pub(super) struct CallRow {
    pub key: StepKey,
    pub kind: TraceNodeKind,
    pub word: String,
    pub title: String,
    pub meta: Option<String>,
}

/// A page, read: its type, title and facts, and what it holds.
pub(super) struct PageView {
    pub kind: TraceNodeKind,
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
    /// Its views, when it has more than one (a Prompt node's, a request's
    /// that says what it was sent), and the one shown.
    pub tabs: &'static [PageTab],
    pub tab: Option<PageTab>,
    /// What the view shown holds, when it is not the text or the calls.
    pub read: Option<Rc<PageRead>>,
    /// What a request was sent.
    pub sent: Option<SentWith>,
}

/// What a view of a page holds, read once: `kept`'s when it was read for
/// the same page, view and state of what the requests were sent (a version
/// let go changes it, and the page then says so), else read by `read` and
/// kept. A Prompt page's Diff runs a line diff and its Tools lay out every
/// schema; the pane is drawn on every streamed delta.
fn kept_read(
    kept: &mut Option<PageReadKept>,
    key: &StepKey,
    tab: PageTab,
    transcript: &agent::turn::Transcript,
    read: impl FnOnce() -> Option<PageRead>,
) -> Option<Rc<PageRead>> {
    let generation = transcript.sent_generation();
    if let Some(was) = kept
        .as_ref()
        .filter(|was| was.key == *key && was.tab == tab && was.generation == generation)
    {
        return Some(was.read.clone());
    }
    let read = Rc::new(read()?);
    *kept = Some(PageReadKept {
        key: key.clone(),
        tab,
        generation,
        read: read.clone(),
    });
    Some(read)
}

/// The tab of `tabs` a page shows: `chosen` when it is one of them, else
/// the first.
fn tab_of(tabs: &[PageTab], chosen: PageTab) -> Option<PageTab> {
    tabs.contains(&chosen)
        .then_some(chosen)
        .or_else(|| tabs.first().copied())
}

/// What the facts block over a step says: its type and its facts.
pub(super) struct StepFacts {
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
                key: StepKey::Call(facts.call.clone()),
                kind: TraceNodeKind::of(&node.kind),
                word: words.word,
                title: words.title,
                meta: words.meta,
            })
        })
        .collect()
}

/// What the pane's pages read: the conversation, the Trace view's plane
/// while the Trace view is shown and the plane has read the conversation as
/// it is now, and the transcript's revision and the window's tick they are
/// read at.
pub(super) struct PageSource<'a> {
    conversation: &'a Conversation,
    plane: Option<&'a TraceState>,
    revision: u64,
    tick: u32,
}

impl<'a> PageSource<'a> {
    /// What the pages read: the `conversation`, the `plane` while the Trace
    /// view is shown and it has read the conversation as it is now, and the
    /// `revision` and the `tick` they are read at.
    pub(super) const fn new(
        conversation: &'a Conversation,
        plane: Option<&'a TraceState>,
        revision: u64,
        tick: u32,
    ) -> Self {
        Self {
            conversation,
            plane,
            revision,
            tick,
        }
    }
}

/// A turn's trace as the Steps tab last read it for its facts.
struct Traced {
    turn: usize,
    /// It had ended, and so never changes.
    ended: bool,
    /// The conversation's revision and the window's tick it was read at.
    revision: u64,
    tick: u32,
    read: Rc<TraceTurn>,
}

/// A view of a page as it was read, for the page, view and state of what
/// the requests were sent it was read at.
struct PageReadKept {
    key: StepKey,
    tab: PageTab,
    generation: u64,
    read: Rc<PageRead>,
}

/// The traces and the page views the Steps tab read, kept, and the view a
/// page of each kind shows.
pub(super) struct PageReads {
    /// The trace of the turn the Steps tab last read for its facts, by
    /// turn, with whether that turn had ended (and so is read once).
    traced: Vec<Traced>,
    /// The view a Prompt node's page shows, and a request's: kept from one
    /// page of the kind to the next, so a walk compares like with like.
    prompt_tab: PageTab,
    request_tab: PageTab,
    /// The view of a page last read ([`PageView::read`]).
    read: Option<PageReadKept>,
}

impl Default for PageReads {
    fn default() -> Self {
        Self {
            traced: Vec::new(),
            prompt_tab: PageTab::Diff,
            request_tab: PageTab::Reply,
            read: None,
        }
    }
}

#[cfg(test)]
impl PageReads {
    /// The turns kept, each with the address of its read: a frame that
    /// reads a turn again changes it.
    pub(super) fn traced(&self) -> Vec<(usize, usize)> {
        self.traced
            .iter()
            .map(|kept| (kept.turn, Rc::as_ptr(&kept.read).addr()))
            .collect()
    }
}

impl PageReads {
    /// Forget the turns and the page read of the conversation that was
    /// cleared.
    pub(super) fn reset(&mut self) {
        self.traced.clear();
        self.read = None;
    }

    /// A page of its kind shows the view `tab` from now on.
    fn show_tab(&mut self, tab: PageTab) {
        if PageTab::PROMPT.contains(&tab) {
            self.prompt_tab = tab;
        } else {
            self.request_tab = tab;
        }
    }

    /// The trace of turn `turn` as the pane reads it: the Trace view's when
    /// it is on and has read it, else read here once per change of the
    /// conversation (its revision, and the tick while it runs, which moves
    /// a running step's time), and kept once it has ended (a turn that ended
    /// never changes). The last [`TRACED`] turns read are kept: the turn
    /// that runs (the walk's) and the one the step shown is of (its facts')
    /// are read once each, not each in turn.
    pub(super) fn trace_turn(
        &mut self,
        turn: usize,
        source: &PageSource<'_>,
    ) -> Option<Rc<TraceTurn>> {
        // The plane's read, once it has read the conversation as it is now.
        if let Some(plane) = source.plane {
            if let Some(read) = plane.turn(turn) {
                return Some(read);
            }
        }
        let (revision, tick) = (source.revision, source.tick);
        let kept = self.traced.iter().position(|kept| kept.turn == turn);
        if let Some(kept) = kept.map(|at| &self.traced[at]) {
            if kept.ended || (kept.revision, kept.tick) == (revision, tick) {
                return Some(kept.read.clone());
            }
        }
        let read = Rc::new(source.conversation.trace_turn(turn)?);
        if let Some(at) = kept {
            self.traced.remove(at);
        } else if self.traced.len() >= TRACED {
            self.traced.remove(0);
        }
        self.traced.push(Traced {
            turn,
            ended: read.outcome != TurnStatus::Running,
            revision,
            tick,
            read: read.clone(),
        });
        Some(read)
    }

    /// The facts block over the step `key` of turn `turn`: its node's type
    /// and facts. Nothing for a step the trace has no node for (your own
    /// `!cmd`).
    pub(super) fn step_facts(
        &mut self,
        turn: usize,
        key: &StepKey,
        source: &PageSource<'_>,
    ) -> Option<StepFacts> {
        let step = key.step_ref()?;
        let read = self.trace_turn(turn, source)?;
        let node = read.node_of_step(&step)?;
        let offset = source.conversation.clock().offset();
        Some(StepFacts {
            word: read.words(node).word,
            facts: read.facts(node, offset),
        })
    }

    /// The page `key` opens, read; `None` when it is no page, or its node is
    /// no longer in its turn.
    pub(super) fn page_view(&mut self, key: &StepKey, source: &PageSource<'_>) -> Option<PageView> {
        let offset = source.conversation.clock().offset();
        match key {
            StepKey::Turn(turn) => {
                let read = self.trace_turn(*turn, source)?;
                let caption = read.turn_caption();
                Some(PageView {
                    kind: TraceNodeKind::of(&NodeKind::End(read.outcome)),
                    word: caption.word,
                    title: caption.title,
                    turn: *turn,
                    facts: read.turn_facts(offset),
                    shares: read.shares(),
                    text: None,
                    calls: Vec::new(),
                    calls_title: present::CALLS_MADE,
                    tabs: &[],
                    tab: None,
                    read: None,
                    sent: None,
                })
            }
            StepKey::Node { turn, id } => {
                let read = self.trace_turn(*turn, source)?;
                let node = read.node(*id)?;
                let words = read.words(node);
                let mut calls_title = present::CALLS_MADE;
                let (mut tabs, mut tab, mut read_view, mut sent): (&'static [PageTab], _, _, _) =
                    (&[], None, None, None);
                let transcript = source.conversation.transcript();
                let (text, calls) = match &node.kind {
                    NodeKind::Prompt(facts) => {
                        // The first has nothing to compare with: no Diff.
                        tabs = if facts.initial {
                            &PageTab::PROMPT[1..]
                        } else {
                            &PageTab::PROMPT
                        };
                        tab = tab_of(tabs, self.prompt_tab);
                        read_view = tab.and_then(|tab| {
                            kept_read(&mut self.read, key, tab, transcript, || {
                                transcript.prompt_page(*turn, *id, tab)
                            })
                        });
                        (None, Vec::new())
                    }
                    NodeKind::Request(facts) => {
                        sent = transcript.sent_with(*turn, facts.n);
                        tabs = PageTab::request(read.thought_in(*id), sent.is_some());
                        tab = tab_of(tabs, self.request_tab);
                        if tab == Some(PageTab::Thinking) {
                            (
                                source.conversation.request_thought(*turn, facts.n),
                                Vec::new(),
                            )
                        } else if tab == Some(PageTab::Sent) {
                            read_view =
                                kept_read(&mut self.read, key, PageTab::Sent, transcript, || {
                                    transcript.sent_tail(*turn, facts.n)
                                });
                            (None, Vec::new())
                        } else {
                            match source.conversation.request_text(*turn, facts.n) {
                                Some(text) => (Some(text), Vec::new()),
                                None => (None, call_rows(&read, read.calls_of(facts.n))),
                            }
                        }
                    }
                    NodeKind::You => (source.conversation.message_of(*turn), Vec::new()),
                    NodeKind::Text { answer: true } => (
                        source
                            .conversation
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
                    NodeKind::Waiting { held, .. } => {
                        calls_title = present::CALL_HELD;
                        (None, call_rows(&read, read.node(*held).into_iter()))
                    }
                    // What lulu sent the model on its own, as it was sent.
                    NodeKind::Nudge(nudge) => (nudge.text.clone(), Vec::new()),
                    // Its facts say it all: what was, what is, what was shed,
                    // what could not be placed; your own run whose row is not
                    // in the conversation.
                    NodeKind::Hook
                    | NodeKind::Context(_)
                    | NodeKind::Setting(_)
                    | NodeKind::Unplaced(_)
                    | NodeKind::Tool(_) => (None, Vec::new()),
                    _ => return None,
                };
                Some(PageView {
                    kind: TraceNodeKind::of(&node.kind),
                    word: words.word,
                    title: words.title,
                    turn: *turn,
                    facts: read.facts(node, offset),
                    shares: Vec::new(),
                    text: text.filter(|text| !text.trim().is_empty()),
                    calls,
                    calls_title,
                    tabs,
                    tab,
                    read: read_view,
                    sent,
                })
            }
            StepKey::Call(_) | StepKey::Block(..) => None,
        }
    }
}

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
fn names_width(tokens: &Tokens) -> f32 {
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

/// The sections over a step or a page (`sections`): its Details, the facts
/// two to a row where they fit whole ([`facts_block`]), then a section for
/// each fact that is a long list, which the details leave out.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub(super) fn fact_sections(
    session_view: &SessionView,
    word: &str,
    facts: &[Fact],
    width: f32,
    tokens: &Tokens,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Vec<AnyElement> {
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
fn shares(shares: &[Share], tokens: &Tokens) -> AnyElement {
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

/// A page's head: its type's tile and word, its title, and at its right
/// end where it is in the walk (`7 of 27 · turn 2`), as a step's says.
fn head(page: &PageView, place: &str, tokens: &Tokens) -> AnyElement {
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
        .child(crate::views::trace::tile(
            page.kind,
            space::compact(tokens.size),
            tokens,
        ))
        .child(
            div()
                .flex_none()
                .strong()
                .text_color(tokens.text)
                .child(SharedString::from(page.word.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(tokens.muted)
                .child(SharedString::from(page.title.clone())),
        )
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

/// The calls a page lists, a row each: its tile and word, its title and
/// what qualifies it; a press opens its step.
fn calls(
    title: &'static str,
    rows: Vec<CallRow>,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    v_flex()
        .id("pane-calls")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(space::LARGE))
        .py(px(space::MEDIUM))
        .gap(px(space::XS))
        .child(
            div()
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
        .into_any_element()
}

/// One call a page lists (`pane-call-N`): its tile and word, its title and
/// what qualifies it; a press opens its step.
pub(super) fn call_row(
    at: usize,
    row: CallRow,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let raised = tokens.raised;
    let key = row.key.clone();
    h_flex()
        .id(("pane-call", at))
        .test_support()
        .aria_label(SharedString::from(format!("{}: {}", row.word, row.title)))
        .flex_none()
        .gap(px(space::SMALL))
        .items_center()
        .px(px(space::SMALL))
        .py(px(space::XS))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .on_click(cx.listener(move |session_view, _, window, cx| {
            session_view.open_step(key.clone(), window, cx);
        }))
        .child(kind_word(row.kind, &row.word, tokens))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.text)
                .child(SharedString::from(row.title)),
        )
        .children(row.meta.map(|meta| {
            div()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.muted)
                .child(SharedString::from(meta))
        }))
        .into_any_element()
}

/// A Prompt node's Diff as one block: each section under its title, its
/// change drawn as a step's whole diff is, or why there is none; its rows
/// line up one for one with the view's rows, which the search reads.
fn diff_of(read: &PageRead, tokens: &Tokens, cx: &App) -> DiffBlock {
    let theme = highlight_theme(cx);
    let mut rows = Vec::new();
    for section in &read.diff {
        rows.push(DiffRow::Hunk(section.title.clone()));
        match (&section.change, section.note) {
            (Some(change), _) => rows.extend(
                DiffBlock::build(change, agent::turn::diff::Extent::Whole, &theme, tokens).rows,
            ),
            (None, Some(note)) => rows.push(DiffRow::Hunk(note.to_string())),
            (None, None) => {}
        }
    }
    DiffBlock { rows, more: None }
}

/// A page's views as tabs (`pane-view-0`…): the one shown underlined; a
/// press shows another, and the pane keeps the choice for the next page of
/// the kind.
fn views_bar(
    tabs: &'static [PageTab],
    shown: PageTab,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = *tokens;
    h_flex()
        .id("pane-views")
        .test_support()
        .aria_value(SharedString::from(shown.words()))
        .flex_none()
        .gap(px(space::XS))
        .px(px(space::LARGE))
        .border_b_1()
        .border_color(tokens.line)
        .slot(TextRole::Meta, &tokens)
        .children(tabs.iter().enumerate().map(|(at, tab)| {
            let tab = *tab;
            let on = tab == shown;
            div()
                .id(("pane-view", at))
                .test_support()
                .aria_label(SharedString::from(tab.words()))
                .aria_selected(on)
                .flex_none()
                .px(px(space::SMALL))
                .py(px(space::XS))
                .mb(px(-1.))
                .cursor_pointer()
                .border_b_2()
                .border_color(if on { tokens.chip_paste } else { tokens.sunk })
                .text_color(if on { tokens.text } else { tokens.muted })
                .emphasis(on)
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    session_view.pane.pages.show_tab(tab);
                    session_view.pane.scroll = gpui_kit::ScrollHandle::new();
                    cx.notify();
                }))
                .child(tab.words())
        }))
        .into_any_element()
}

/// What a request was sent (`pane-sent`): its system prompt, tools and
/// blocks, each changed here or unchanged since an earlier request, a press
/// on one opening the Prompt node that says it changed; then how it asked
/// to be answered and what was added at its end.
fn sent_part(sent: &SentWith, tokens: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
    let name_w = names_width(tokens);
    let raised = tokens.raised;
    v_flex()
        .id("pane-sent")
        .test_support()
        .flex_none()
        .gap(px(space::XS))
        .px(px(space::LARGE))
        .pb(px(space::MEDIUM))
        .slot(TextRole::Meta, tokens)
        .children(sent.pieces.iter().enumerate().map(|(at, piece)| {
            let row = h_flex()
                .id(("pane-sent-piece", at))
                .test_support()
                .aria_label(SharedString::from(piece.name))
                .aria_value(SharedString::from(piece.words.clone()))
                .gap(px(space::SMALL))
                .items_start()
                .rounded(px(4.))
                .child(
                    div()
                        .flex_none()
                        .w(px(name_w))
                        .text_color(tokens.hint)
                        .truncate()
                        .child(piece.name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if piece.prompt.is_some() {
                            tokens.chip_paste
                        } else {
                            tokens.text
                        })
                        .child(SharedString::from(piece.words.clone())),
                );
            match piece.prompt {
                Some((id, turn)) => row
                    .cursor_pointer()
                    .hover(move |row| row.bg(raised))
                    .on_click(cx.listener(move |session_view, _, window, cx| {
                        session_view.open_step(StepKey::Node { turn, id }, window, cx);
                    }))
                    .into_any_element(),
                None => row.into_any_element(),
            }
        }))
        .children(sent.facts.iter().enumerate().map(|(at, fact)| {
            h_flex()
                .gap(px(space::SMALL))
                .items_start()
                .child(
                    div()
                        .flex_none()
                        .w(px(name_w))
                        .text_color(tokens.hint)
                        .truncate()
                        .child(fact.name),
                )
                .child(
                    div()
                        .id(("pane-sent-fact", at))
                        .test_support()
                        .aria_label(SharedString::from(fact.name))
                        .aria_value(SharedString::from(fact.value.clone()))
                        .flex_1()
                        .min_w_0()
                        .text_color(match fact.tone {
                            FactTone::Quiet => tokens.hint,
                            _ => tokens.text,
                        })
                        // A long list a row an item, all of it: what a
                        // request was sent at its end is a few blocks.
                        .child(if fact.items.is_empty() {
                            div()
                                .child(SharedString::from(fact.value.clone()))
                                .into_any_element()
                        } else {
                            v_flex()
                                .children(
                                    fact.items
                                        .iter()
                                        .map(|item| SharedString::from(item.clone())),
                                )
                                .into_any_element()
                        }),
                )
        }))
        .into_any_element()
}

/// The text a page holds as the rows the search looks in and `y` copies.
fn rows_of(text: &str) -> Vec<DetailRow> {
    text.split('\n')
        .map(|line| DetailRow {
            text: line.to_string(),
            tone: PieceTone::Text,
        })
        .collect()
}

/// What a frame of a page of the Trace view on the Steps tab wrote, and what
/// its draw reads: the page as read, `None` for a node that is gone, and its
/// place in the walk.
pub(super) struct PageShown {
    page: Option<PageView>,
    place: String,
}

impl PageShown {
    /// The frame's writes, in the order the page has always made them: the
    /// page reads, the text or view drawn again when it changed (and the
    /// step drawn before forgotten for a node that is gone), the walk the
    /// place is read in, and the line a search brings into view.
    pub(super) fn of(
        session_view: &mut SessionView,
        key: &StepKey,
        tokens: &Tokens,
        cx: &mut Context<SessionView>,
    ) -> Self {
        let (pages, source) = session_view.page_reads();
        let Some(page) = pages.page_view(key, &source) else {
            // Nothing of the step shown before stays to be searched or copied.
            session_view.pane.drawn = None;
            return Self {
                page: None,
                place: String::new(),
            };
        };
        // The text, or the view shown, drawn again only when it changed: the
        // search reads it, and `y` copies it.
        let text = page.text.clone().unwrap_or_default();
        let size = page
            .read
            .as_ref()
            .map_or(text.len(), |read| read.rows.len());
        let same = session_view.pane.drawn.as_ref().is_some_and(|drawn| {
            drawn.key == *key
                && drawn.block == size
                && drawn.tab == page.tab
                && drawn.dark == tokens.dark
        });
        if !same {
            let (lines, diff) = match &page.read {
                Some(read) => (
                    read.rows.clone(),
                    (!read.diff.is_empty()).then(|| Rc::new(diff_of(read, tokens, cx))),
                ),
                None if text.is_empty() => (Vec::new(), None),
                None => (rows_of(&text), None),
            };
            session_view.pane.drawn = Some(DrawnStep {
                key: key.clone(),
                block: size,
                progress: None,
                link: None,
                dark: tokens.dark,
                lines: Rc::new(lines),
                diff,
                tab: page.tab,
                folds: page.read.clone().filter(|read| !read.folds.is_empty()),
            });
        }
        let place = session_view.place_of(key, Some(page.turn));
        if page.text.is_some() || page.read.is_some() {
            super::steps::reveal(&mut session_view.pane, tokens);
        }
        Self {
            page: Some(page),
            place,
        }
    }

    /// The Steps tab on a page: its head, its facts, and its text (searched
    /// and copied as a step's content), its calls or where its time went.
    pub(super) fn draw(
        &self,
        session_view: &SessionView,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SessionView>,
    ) -> AnyElement {
        let Some(page) = &self.page else {
            return super::empty(present::NODE_GONE, tokens);
        };
        let head = head(page, &self.place, tokens);
        let width = session_view.pane_room(window);
        let mut parts = fact_sections(
            session_view,
            &page.word,
            &page.facts,
            width,
            tokens,
            window,
            cx,
        );
        if !page.shares.is_empty() {
            let copy = page
                .shares
                .iter()
                .map(|share| format!("{}: {}", share.name(), share.words()))
                .collect::<Vec<_>>()
                .join("\n");
            let body = shares(&page.shares, tokens);
            parts.push(sections::section(
                session_view,
                sections::Head {
                    section: PaneSection::Shares,
                    title: present::TIME_WENT,
                    summary: None,
                    copy,
                },
                move || body,
                tokens,
                cx,
            ));
        }
        if let Some(sent) = page.sent.as_ref() {
            let copy = sent
                .pieces
                .iter()
                .map(|piece| format!("{}: {}", piece.name, piece.words))
                .chain(std::iter::once(sections::facts_text(&sent.facts)))
                .collect::<Vec<_>>()
                .join("\n");
            let body = sent_part(sent, tokens, cx);
            parts.push(sections::section(
                session_view,
                sections::Head {
                    section: PaneSection::Sent,
                    title: present::SENT_WITH,
                    summary: None,
                    copy,
                },
                move || body,
                tokens,
                cx,
            ));
        }
        let upper = sections::upper(parts, upper_most(window), &session_view.pane.upper_scroll);
        let views = page
            .tab
            .map(|shown| views_bar(page.tabs, shown, tokens, cx));
        let held = if page.text.is_some() || page.read.is_some() {
            Some(super::steps::content(&session_view.pane, tokens, cx))
        } else if !page.calls.is_empty() {
            Some(calls(page.calls_title, page.calls.clone(), tokens, cx))
        } else {
            None
        };
        let lower = super::steps::notice(&session_view.pane, tokens);
        v_flex()
            .id("pane-page")
            .test_support()
            .flex_1()
            .min_h_0()
            .child(head)
            .children(upper)
            .children(views)
            .children(held)
            .children(lower)
            .into_any_element()
    }
}

/// The most the sections over what a step or a page holds take: half the
/// window's height, so what it holds keeps the other half.
pub(super) fn upper_most(window: &Window) -> f32 {
    f32::from(window.viewport_size().height) / 2.
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Prompt node's view and a request's are kept apart.
    #[test]
    fn a_view_chosen_is_kept_for_its_kind_of_page() {
        let mut pages = PageReads::default();
        pages.show_tab(PageTab::Sent);
        pages.show_tab(PageTab::PROMPT[1]);
        assert_eq!(
            (pages.prompt_tab, pages.request_tab),
            (PageTab::PROMPT[1], PageTab::Sent)
        );
    }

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
