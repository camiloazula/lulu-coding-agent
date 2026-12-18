//! What a page reads of a turn's trace: the traces and the page views kept
//! read, the view of a page of each kind, and a step's facts.

use std::rc::Rc;

use agent::present;
use agent::turn::trace::{
    Caption, Fact, NodeKind, PageRead, PageTab, SentWith, Share, TraceTurn, TurnFacts, TurnStatus,
};

use crate::conversation::Conversation;
use crate::icons::TraceNodeKind;
use crate::views::pane::StepKey;
use crate::views::TraceState;

/// How many turns' traces the pane keeps read ([`PageReads::trace_turn`]).
const TRACED: usize = 2;

/// A call a page lists: a row that opens its step.
#[derive(Clone)]
pub(in crate::views::pane) struct CallRow {
    pub key: StepKey,
    pub kind: TraceNodeKind,
    pub word: String,
    pub title: String,
    pub meta: Option<String>,
}

/// A page, read: its type, title and facts, and what it holds.
pub(in crate::views::pane) struct PageView {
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
pub(in crate::views::pane) struct StepFacts {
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
pub(in crate::views::pane) struct PageSource<'a> {
    conversation: &'a Conversation,
    plane: Option<&'a TraceState>,
    revision: u64,
    tick: u32,
}

impl<'a> PageSource<'a> {
    /// What the pages read: the `conversation`, the `plane` while the Trace
    /// view is shown and it has read the conversation as it is now, and the
    /// `revision` and the `tick` they are read at.
    pub(in crate::views::pane) const fn new(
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
pub(in crate::views::pane) struct PageReads {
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
    pub(in crate::views::pane) fn traced(&self) -> Vec<(usize, usize)> {
        self.traced
            .iter()
            .map(|kept| (kept.turn, Rc::as_ptr(&kept.read).addr()))
            .collect()
    }
}

impl PageReads {
    /// Forget the turns and the page read of the conversation that was
    /// cleared.
    pub(in crate::views::pane) fn reset(&mut self) {
        self.traced.clear();
        self.read = None;
    }

    /// A page of its kind shows the view `tab` from now on.
    pub(super) fn show_tab(&mut self, tab: PageTab) {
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
    pub(in crate::views::pane) fn trace_turn(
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
    pub(in crate::views::pane) fn step_facts(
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
            facts: TurnFacts {
                turn: &read,
                offset,
            }
            .of_node(node),
        })
    }

    /// The page `key` opens, read; `None` when it is no page, or its node is
    /// no longer in its turn.
    pub(in crate::views::pane) fn page_view(
        &mut self,
        key: &StepKey,
        source: &PageSource<'_>,
    ) -> Option<PageView> {
        let offset = source.conversation.clock().offset();
        match key {
            StepKey::Turn(turn) => {
                let read = self.trace_turn(*turn, source)?;
                let caption = Caption::of_turn(&read);
                Some(PageView {
                    kind: TraceNodeKind::of(&NodeKind::End(read.outcome)),
                    word: caption.word,
                    title: caption.title,
                    turn: *turn,
                    facts: TurnFacts {
                        turn: &read,
                        offset,
                    }
                    .of_turn(),
                    shares: Share::of(&read),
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
                    facts: TurnFacts {
                        turn: &read,
                        offset,
                    }
                    .of_node(node),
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
}
