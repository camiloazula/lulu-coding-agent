//! What the reducer records of a turn for its trace, as the events arrive:
//! when each request, call, wait, thought, text and hook began and ended, on
//! the reducer's clock ([`Transcript::apply_at`]). The blocks keep what a
//! turn says; this keeps when, and which request each part belongs to.
//! [`Transcript::trace`] reads the two together.

use std::time::Instant;

use model::{StopReason, ToolLabel, Usage};

use super::sent::{SentRefs, Taken};
use super::{NodeId, NodeStatus, PromptFacts};
use crate::turn::Transcript;
use crate::{present, AgentEvent, RequestEnding};

/// How much of a part's text is kept for its first line: past this, or once
/// a line with words in it is whole, the rest is not.
const HEAD_BYTES: usize = 512;

/// One turn's record.
#[derive(Debug, Clone)]
pub(in crate::turn) struct TraceLog {
    pub(super) you: NodeId,
    pub(super) end: NodeId,
    /// The fold of calls made before any request (none is a request's).
    pub(super) loose_fold: NodeId,
    pub(super) requests: Vec<RequestLog>,
    pub(super) calls: Vec<CallLog>,
    pub(super) waits: Vec<WaitLog>,
    pub(super) parts: Vec<PartLog>,
    pub(super) asides: Vec<AsideLog>,
    /// The Prompt nodes: what a request was sent, where it changed.
    pub(super) prompts: Vec<PromptLog>,
    /// The request what streams now belongs to: the last one started. The
    /// calls its reply makes start after its end and are still its own.
    pub(super) current: Option<u32>,
    /// The turn's tokens, in and out, once `Done` says them.
    pub(super) totals: Option<(u32, u32)>,
}

#[derive(Debug, Clone)]
pub(super) struct RequestLog {
    pub(super) id: NodeId,
    /// The fold its reply's calls make when there are more than
    /// [`super::FAN_MAX`].
    pub(super) fold: NodeId,
    pub(super) n: u32,
    pub(super) model: String,
    pub(super) began: Instant,
    pub(super) ended: Option<Instant>,
    /// How it ended, when its own `RequestEnd` said (not the turn's end).
    pub(super) ending: Option<RequestEnding>,
    pub(super) usage: Usage,
    /// The server reported the cache counts in `usage`.
    pub(super) cache_reported: bool,
    pub(super) first_token_ms: Option<u64>,
    pub(super) stop: Option<StopReason>,
    /// The start of the text it streamed.
    pub(super) head: String,
    /// When a capability or the run last sent its text back.
    pub(super) drafted: Option<Instant>,
    /// What it was sent, by version.
    pub(super) sent: Option<SentRefs>,
}

/// A Prompt node: request `n` was sent another system prompt, tool set or
/// blocks than the request before it (or is the conversation's first).
#[derive(Debug, Clone)]
pub(super) struct PromptLog {
    pub(super) id: NodeId,
    /// The request it was sent with, by its node.
    pub(super) request: NodeId,
    pub(super) began: Instant,
    pub(super) facts: PromptFacts,
    /// What the request was sent, and what the request before it was.
    pub(super) refs: SentRefs,
    pub(super) before: Option<SentRefs>,
}

#[derive(Debug, Clone)]
pub(super) struct CallLog {
    pub(super) id: NodeId,
    pub(super) call_id: String,
    pub(super) request: Option<u32>,
    pub(super) name: String,
    pub(super) label: ToolLabel,
    /// When it started, or was first heard of (its question).
    pub(super) began: Instant,
    pub(super) ended: Option<Instant>,
    /// How it ended, once it has.
    pub(super) status: Option<NodeStatus>,
    /// The size its result reports (`112 lines`), once it has ended.
    pub(super) size: String,
}

#[derive(Debug, Clone)]
pub(super) struct WaitLog {
    pub(super) id: NodeId,
    pub(super) call_id: String,
    pub(super) began: Instant,
    pub(super) ended: Option<Instant>,
    /// What the person answered: `Some(true)` an allow, `Some(false)` a
    /// deny, `None` while it is open or when it closed unanswered (the call
    /// or the turn ended first).
    pub(super) allowed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PartKind {
    Thinking,
    Text,
    Draft { capability: String, reason: String },
}

#[derive(Debug, Clone)]
pub(super) struct PartLog {
    pub(super) id: NodeId,
    pub(super) kind: PartKind,
    pub(super) request: Option<u32>,
    pub(super) began: Instant,
    pub(super) ended: Option<Instant>,
    pub(super) head: String,
    /// It has words in it, not only whitespace: a thought that is a step of
    /// the detail view ([`crate::turn::detail::is_step`]).
    pub(super) shown: bool,
    /// It carries on the block of the part before it, which a reply
    /// continued in the next request (past the length limit) left open.
    pub(super) continues: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AsideKind {
    Hook,
    Context,
}

#[derive(Debug, Clone)]
pub(super) struct AsideLog {
    pub(super) id: NodeId,
    pub(super) kind: AsideKind,
    pub(super) label: String,
    pub(super) request: Option<u32>,
    pub(super) began: Instant,
    pub(super) ended: Option<Instant>,
    /// A compaction still running: its `Compacted` gives its words.
    pub(super) compacting: bool,
}

impl TraceLog {
    pub(in crate::turn) fn new(ids: &mut u64) -> Self {
        let mut next = || {
            *ids += 1;
            NodeId(*ids)
        };
        Self {
            you: next(),
            end: next(),
            loose_fold: next(),
            requests: Vec::new(),
            calls: Vec::new(),
            waits: Vec::new(),
            parts: Vec::new(),
            asides: Vec::new(),
            prompts: Vec::new(),
            current: None,
            totals: None,
        }
    }

    /// The turn's tokens, in and out: what `Done` said, else the sum of its
    /// requests' so far.
    pub(super) fn tokens(&self) -> (u32, u32) {
        self.totals.unwrap_or_else(|| {
            self.requests.iter().fold((0, 0), |(i, o), request| {
                (
                    i + request.usage.input_tokens,
                    o + request.usage.output_tokens,
                )
            })
        })
    }

    /// A question waits on you: a wait not yet answered.
    pub(super) fn waits_on_you(&self) -> bool {
        self.waits.iter().any(|wait| wait.ended.is_none())
    }

    fn request_mut(&mut self, n: u32) -> Option<&mut RequestLog> {
        self.requests
            .iter_mut()
            .rev()
            .find(|request| request.n == n)
    }

    fn current_mut(&mut self) -> Option<&mut RequestLog> {
        let n = self.current?;
        self.request_mut(n)
    }

    fn call_mut(&mut self, call_id: &str) -> Option<&mut CallLog> {
        self.calls
            .iter_mut()
            .rev()
            .find(|call| call.call_id == call_id)
    }

    /// The waits on `call_id` still open close at `at`, answered or not.
    fn close_waits(&mut self, call_id: &str, at: Instant, allowed: Option<bool>) {
        for wait in &mut self.waits {
            if wait.call_id == call_id && wait.ended.is_none() {
                wait.ended = Some(at);
                wait.allowed = allowed;
            }
        }
    }

    fn close_aside(&mut self, kind: AsideKind, at: Instant) -> Option<&mut AsideLog> {
        let aside = self
            .asides
            .iter_mut()
            .rev()
            .find(|aside| aside.kind == kind && aside.ended.is_none())?;
        aside.ended = Some(at);
        Some(aside)
    }

    /// Everything still open ends at `at`: the turn is over.
    pub(in crate::turn) fn close(&mut self, at: Instant) {
        for request in &mut self.requests {
            request.ended.get_or_insert(at);
        }
        for call in &mut self.calls {
            call.ended.get_or_insert(at);
            call.status.get_or_insert(NodeStatus::Stopped);
        }
        for wait in &mut self.waits {
            wait.ended.get_or_insert(at);
        }
        for part in &mut self.parts {
            part.ended.get_or_insert(at);
        }
        for aside in &mut self.asides {
            aside.ended.get_or_insert(at);
        }
    }
}

/// Add `data` to `head` until it holds a whole line with words in it, and
/// never past [`HEAD_BYTES`] (cut where a character ends).
fn grow_head(head: &mut String, data: &str) {
    let whole = head.len() >= HEAD_BYTES
        || head
            .split_inclusive('\n')
            .any(|line| line.ends_with('\n') && !line.trim().is_empty());
    if whole {
        return;
    }
    let mut end = data.len().min(HEAD_BYTES - head.len());
    while !data.is_char_boundary(end) {
        end -= 1;
    }
    head.push_str(&data[..end]);
}

impl Transcript {
    pub(super) fn next_node(&mut self) -> NodeId {
        self.node_ids += 1;
        NodeId(self.node_ids)
    }

    /// The running turn's record: the last turn's, while it has not ended.
    fn log_mut(&mut self) -> Option<&mut TraceLog> {
        self.marks
            .last_mut()
            .filter(|mark| mark.ended.is_none())
            .map(|mark| &mut mark.log)
    }

    /// Record what `event` says of the turn's time beyond its blocks: a
    /// request's boundaries, a question, a rejected draft, a hook, a cut.
    /// The calls, thoughts and text are recorded where their blocks are
    /// made, so a call settled already is passed over as it is there.
    pub(in crate::turn) fn trace_event(&mut self, event: &AgentEvent) {
        let now = self.now();
        // What a request was sent is kept whether or not a turn is open, so
        // a later request that refers to it finds it.
        let mut taken: Option<Taken> = match event {
            AgentEvent::RequestStart { n, sent, .. } => Some(self.take_sent(*n, sent)),
            _ => None,
        };
        // The events that make a node take their ids (a request three: its
        // own, its fold's and the part it carries on); the rest take none.
        let makes_node = matches!(
            event,
            AgentEvent::RequestStart { .. }
                | AgentEvent::ApprovalRequest { .. }
                | AgentEvent::DraftRejected { .. }
                | AgentEvent::HookRunning { label: Some(_) }
                | AgentEvent::Compacting
                | AgentEvent::Compacted { .. }
                | AgentEvent::PromptCut { .. }
                | AgentEvent::ThinkingCut { .. }
                | AgentEvent::ThinkingRepeat { .. }
                | AgentEvent::RepeatCut { .. }
        );
        let (id, fold, carried) = if makes_node && self.log_mut().is_some() {
            (self.next_node(), self.next_node(), self.next_node())
        } else {
            (NodeId(0), NodeId(0), NodeId(0))
        };
        let mut active = self.active_part;
        let Some(log) = self.log_mut() else {
            return;
        };
        let current = log.current;
        let point = |kind: AsideKind, label: String| AsideLog {
            id,
            kind,
            label,
            request: current,
            began: now,
            ended: Some(now),
            compacting: false,
        };
        match event {
            AgentEvent::RequestStart { n, model, .. } => {
                // A request left open (its end lost) ends where the next
                // begins.
                if let Some(open) = log.current_mut().filter(|open| open.ended.is_none()) {
                    open.ended = Some(now);
                }
                log.requests.push(RequestLog {
                    id,
                    fold,
                    n: *n,
                    model: model.clone(),
                    began: now,
                    ended: None,
                    ending: None,
                    usage: Usage::default(),
                    cache_reported: false,
                    first_token_ms: None,
                    stop: None,
                    head: String::new(),
                    drafted: None,
                    sent: taken.as_ref().map(|taken| taken.refs.clone()),
                });
                if let Some(prompt) = taken.take().and_then(|taken| taken.prompt) {
                    log.prompts.push(PromptLog {
                        id: prompt.id,
                        request: id,
                        began: now,
                        facts: prompt.facts,
                        refs: prompt.refs,
                        before: prompt.before,
                    });
                }
                log.current = Some(*n);
                // A block still open (a reply cut at the length limit, which
                // this request continues) is a part of each request: the
                // part so far ends here, and the rest is this one's.
                let open = active
                    .and_then(|open| log.parts.iter_mut().rev().find(|part| part.id == open))
                    .filter(|part| part.ended.is_none());
                if let Some(part) = open {
                    part.ended = Some(now);
                    let kind = part.kind.clone();
                    log.parts.push(PartLog {
                        id: carried,
                        kind,
                        request: Some(*n),
                        began: now,
                        ended: None,
                        head: String::new(),
                        shown: false,
                        continues: true,
                    });
                    active = Some(carried);
                }
            }
            AgentEvent::RequestEnd {
                n,
                ending,
                usage,
                cache_reported,
                first_token_ms,
                stop,
            } => {
                if let Some(request) = log.request_mut(*n) {
                    request.ended = Some(now);
                    request.ending = Some(*ending);
                    request.usage = usage.clone();
                    request.cache_reported = *cache_reported;
                    request.first_token_ms = *first_token_ms;
                    request.stop.clone_from(stop);
                }
            }
            AgentEvent::TextDelta { data } => {
                if let Some(request) = log.current_mut() {
                    grow_head(&mut request.head, data);
                }
            }
            AgentEvent::ApprovalRequest {
                call_id,
                tool_name,
                label,
                ..
            } => {
                // The question may come before the call's start: the call is
                // heard of here, and its start times it.
                if log.call_mut(call_id).is_none() {
                    log.calls.push(CallLog {
                        id: fold,
                        call_id: call_id.clone(),
                        request: current,
                        name: tool_name.clone(),
                        label: label.clone(),
                        began: now,
                        ended: None,
                        status: None,
                        size: String::new(),
                    });
                }
                if log
                    .call_mut(call_id)
                    .is_some_and(|call| call.ended.is_none())
                {
                    log.waits.push(WaitLog {
                        id,
                        call_id: call_id.clone(),
                        began: now,
                        ended: None,
                        allowed: None,
                    });
                }
            }
            AgentEvent::DraftRejected {
                capability,
                reason,
                draft_solid_bytes,
            } => {
                if let Some(request) = log.current_mut() {
                    request.drafted = Some(now);
                }
                // The text that was the draft is the draft's, as the blocks
                // make it one `RejectedDraft`: the text since the last call
                // (the whole reply), or with a count only this stream's, the
                // current request's (what came before it stands).
                let since = log.calls.iter().map(|call| call.began).max();
                let drafted = |part: &PartLog| {
                    part.kind == PartKind::Text
                        && since.is_none_or(|since| part.began >= since)
                        && (draft_solid_bytes.is_none() || part.request == current)
                };
                let began = log
                    .parts
                    .iter()
                    .filter(|part| drafted(part))
                    .map(|part| part.began)
                    .min()
                    .unwrap_or(now);
                log.parts.retain(|part| !drafted(part));
                log.parts.push(PartLog {
                    id,
                    kind: PartKind::Draft {
                        capability: capability.clone(),
                        reason: reason.clone(),
                    },
                    request: current,
                    began,
                    ended: Some(now),
                    head: String::new(),
                    shown: true,
                    continues: false,
                });
            }
            AgentEvent::HookRunning { label } => {
                // One hook's word at a time, as the live line shows it: a new
                // one ends the last.
                log.close_aside(AsideKind::Hook, now);
                if let Some(label) = label {
                    log.asides.push(AsideLog {
                        ended: None,
                        ..point(AsideKind::Hook, label.clone())
                    });
                }
            }
            AgentEvent::Compacting => log.asides.push(AsideLog {
                ended: None,
                compacting: true,
                ..point(AsideKind::Context, present::COMPACTING.to_string())
            }),
            AgentEvent::Compacted { before, after, .. } => {
                let words = present::compacted(*before, *after);
                match log
                    .close_aside(AsideKind::Context, now)
                    .filter(|aside| aside.compacting)
                {
                    Some(aside) => {
                        aside.label = words;
                        aside.compacting = false;
                    }
                    None => log.asides.push(point(AsideKind::Context, words)),
                }
            }
            AgentEvent::PromptCut { expected, reported } => log.asides.push(point(
                AsideKind::Context,
                present::prompt_cut(*expected, *reported),
            )),
            AgentEvent::ThinkingCut { thought, limit } => log.asides.push(point(
                AsideKind::Context,
                present::thinking_cut(*thought, *limit),
            )),
            AgentEvent::ThinkingRepeat { thought, looped } => log.asides.push(point(
                AsideKind::Context,
                present::thinking_repeat(*thought, *looped),
            )),
            AgentEvent::RepeatCut { dropped, .. } => log
                .asides
                .push(point(AsideKind::Context, present::repeat_cut(*dropped))),
            AgentEvent::Done {
                input_tokens,
                output_tokens,
            } => log.totals = Some((*input_tokens, *output_tokens)),
            _ => {}
        }
        self.active_part = active;
    }

    /// The person answered the question on `call_id` (`allowed`, or not):
    /// the turn stops waiting on them now, and the call's own time starts.
    /// [`crate::question::Prompt::settle`] says it for every frontend that
    /// answers through it.
    pub fn answered(&mut self, call_id: &str, allowed: bool) {
        let now = self.now();
        self.answered_at(call_id, allowed, now);
    }

    /// [`Self::answered`] at `at`.
    pub fn answered_at(&mut self, call_id: &str, allowed: bool, at: Instant) {
        if let Some(log) = self.log_mut() {
            log.close_waits(call_id, at, Some(allowed));
        }
    }

    /// A call started (its `ToolStart`, not for a call settled already).
    pub(in crate::turn) fn trace_call_started(
        &mut self,
        call_id: &str,
        name: &str,
        label: &ToolLabel,
    ) {
        let now = self.now();
        let id = self.next_node();
        let Some(log) = self.log_mut() else {
            return;
        };
        let current = log.current;
        match log.call_mut(call_id) {
            // Heard of by its question first: it starts now.
            Some(call) if call.ended.is_none() => {
                call.began = now;
                call.name = name.to_string();
                call.label = label.clone();
            }
            Some(_) => {}
            None => log.calls.push(CallLog {
                id,
                call_id: call_id.to_string(),
                request: current,
                name: name.to_string(),
                label: label.clone(),
                began: now,
                ended: None,
                status: None,
                size: String::new(),
            }),
        }
    }

    /// A gate renamed a running call (a rewrite, or its question).
    pub(in crate::turn) fn trace_call_renamed(&mut self, call_id: &str, label: &ToolLabel) {
        if let Some(call) = self
            .log_mut()
            .and_then(|log| log.call_mut(call_id))
            .filter(|call| call.ended.is_none())
        {
            call.label = label.clone();
        }
    }

    /// A call ended `status`, with `result` when it has one; one the record
    /// has not heard of is taken from `unstarted` (a call denied before its
    /// start), timed from `since`.
    pub(in crate::turn) fn trace_call_ended(
        &mut self,
        call_id: &str,
        status: NodeStatus,
        result: Option<&str>,
        unstarted: Option<(&str, &ToolLabel, Option<Instant>)>,
    ) {
        let now = self.now();
        let id = self.next_node();
        let Some(log) = self.log_mut() else {
            return;
        };
        log.close_waits(call_id, now, None);
        if log.call_mut(call_id).is_none() {
            let Some((name, label, since)) = unstarted else {
                return;
            };
            let current = log.current;
            log.calls.push(CallLog {
                id,
                call_id: call_id.to_string(),
                request: current,
                name: name.to_string(),
                label: label.clone(),
                began: since.unwrap_or(now),
                ended: None,
                status: None,
                size: String::new(),
            });
        }
        if let Some(call) = log.call_mut(call_id).filter(|call| call.ended.is_none()) {
            call.ended = Some(now);
            call.status = Some(status);
            call.size = present::size(
                super::super::steps::present_step(&call.name),
                status != NodeStatus::Done,
                result.unwrap_or_default(),
            )
            .unwrap_or_default();
        }
    }

    /// A thought or a text block opens: a part of the current request,
    /// whose id the active block keeps until it settles.
    pub(in crate::turn) fn trace_part_began(&mut self, thinking: bool) {
        let now = self.now();
        let id = self.next_node();
        self.active_part = None;
        let Some(log) = self.log_mut() else {
            return;
        };
        let request = log.current;
        log.parts.push(PartLog {
            id,
            kind: if thinking {
                PartKind::Thinking
            } else {
                PartKind::Text
            },
            request,
            began: now,
            ended: None,
            head: String::new(),
            shown: false,
            continues: false,
        });
        self.active_part = Some(id);
    }

    /// The active part streamed `data`.
    pub(in crate::turn) fn trace_part_grew(&mut self, data: &str) {
        let Some(id) = self.active_part else {
            return;
        };
        if let Some(part) = self
            .log_mut()
            .and_then(|log| log.parts.iter_mut().rev().find(|part| part.id == id))
        {
            part.shown |= !data.trim().is_empty();
            grow_head(&mut part.head, data);
        }
    }

    /// The active part settled (its block was flushed).
    pub(in crate::turn) fn trace_part_ended(&mut self) {
        let now = self.now();
        let Some(id) = self.active_part.take() else {
            return;
        };
        if let Some(part) = self
            .log_mut()
            .and_then(|log| log.parts.iter_mut().rev().find(|part| part.id == id))
        {
            part.ended.get_or_insert(now);
        }
    }
}
