//! What each event writes in a turn's record ([`super::record`]): a
//! method per kind of event, given the node ids, the time and the request
//! the event's records take.

use std::time::Instant;

use model::Usage;

use super::changes::{Change, ContextAside, NudgeFacts, SettingName, ShedFacts, ToolChange};
use super::record::{
    compaction, AsideKind, AsideLog, CallLog, NudgeLog, PartKind, PartLog, Placed, PromptLog,
    RequestLog, TraceLog, WaitLog,
};
use super::sent_ledger::TakenSent;
use super::NodeId;
use crate::{present, AgentEvent};

/// What an event's records take: the three ids it may give out (its own,
/// its fold's and the part a request carries on), when it came, and the
/// request what streams now belongs to.
#[derive(Debug, Clone, Copy)]
pub(super) struct NewNode {
    pub(super) id: NodeId,
    pub(super) fold: NodeId,
    pub(super) carried: NodeId,
    pub(super) now: Instant,
    pub(super) current: Option<u32>,
}

impl NewNode {
    /// An aside that happened at once, labelled `label`.
    fn point(&self, kind: AsideKind, label: String) -> AsideLog {
        AsideLog {
            id: self.id,
            kind,
            label,
            request: self.current,
            began: self.now,
            ended: Some(self.now),
            compacting: false,
            context: ContextAside::Cut,
            on: None,
            placed: Placed::During,
        }
    }

    /// A request starts (`RequestStart`): it ends one left open, takes
    /// what it was sent and its Prompt node, its shed sits on its row, and a
    /// part still open carries on in it. Answers the part open after it.
    pub(super) fn request_started(
        &self,
        log: &mut TraceLog,
        event: &AgentEvent,
        mut taken: Option<TakenSent>,
        mut active: Option<NodeId>,
    ) -> Option<NodeId> {
        let AgentEvent::RequestStart { n, model, .. } = event else {
            return active;
        };
        let Self {
            id,
            fold,
            carried,
            now,
            ..
        } = *self;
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
            usage_reported: false,
            first_token_ms: None,
            stop: None,
            broke: None,
            watch: None,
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
        // What it had shed to fit sits on its row.
        match log.shed.take() {
            Some((shed, _, facts)) if facts.request == *n => {
                log.asides.push(AsideLog {
                    id: shed,
                    kind: AsideKind::Context,
                    label: present::shed(facts.results),
                    request: Some(*n),
                    began: now,
                    ended: Some(now),
                    compacting: false,
                    context: ContextAside::Shed(facts),
                    on: Some(id),
                    placed: Placed::During,
                });
            }
            other => {
                log.shed = other;
                log.settle_shed();
            }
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
        active
    }

    /// A request ends (`RequestEnd`): how, and what it used.
    pub(super) fn request_ended(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::RequestEnd {
            n,
            ending,
            usage,
            cache_reported,
            usage_reported,
            first_token_ms,
            stop,
            broke,
            watch,
        } = event
        else {
            return;
        };
        let now = self.now;
        if let Some(request) = log.request_mut(*n) {
            request.ended = Some(now);
            request.ending = Some(*ending);
            request.usage = usage.clone();
            request.cache_reported = *cache_reported;
            request.usage_reported = *usage_reported;
            request.first_token_ms = *first_token_ms;
            request.stop.clone_from(stop);
            request.broke.clone_from(broke);
            request.watch.clone_from(watch);
        }
    }

    /// A question about a call (`ApprovalRequest`): the call, when it was
    /// not heard of yet, and the wait on you.
    pub(super) fn approval_asked(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::ApprovalRequest {
            call_id,
            tool_name,
            label,
            session_rule,
            findings,
            ..
        } = event
        else {
            return;
        };
        let Self {
            id,
            fold,
            now,
            current,
            ..
        } = *self;
        // The question may come before the call's start: the call is
        // heard of here, and its start times it.
        if log
            .call_mut(call_id)
            .is_none_or(|call| call.ended.is_some())
        {
            log.push_call(CallLog {
                id: fold,
                call_id: call_id.clone(),
                nth: 0,
                request: current,
                name: tool_name.clone(),
                label: label.clone(),
                began: now,
                ended: None,
                status: None,
                size: String::new(),
                rewrite: None,
                held: None,
            });
        }
        if let Some(call) = log.call_mut(call_id).filter(|call| call.ended.is_none()) {
            let call = call.id;
            log.waits.push(WaitLog {
                id,
                call,
                began: now,
                ended: None,
                allowed: None,
                for_session: false,
                rule: session_rule.clone(),
                findings: findings.clone(),
            });
        }
    }

    /// A draft sent back (`DraftRejected`): the text that was the draft
    /// becomes the draft's part.
    pub(super) fn draft_rejected(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::DraftRejected {
            capability,
            reason,
            draft_solid_bytes,
        } = event
        else {
            return;
        };
        let Self {
            id, now, current, ..
        } = *self;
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

    /// A hook runs (`HookRunning`), or the last one ended.
    pub(super) fn hook_ran(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::HookRunning { label } = event else {
            return;
        };
        let now = self.now;
        // One hook's word at a time, as the live line shows it: a new
        // one ends the last.
        log.close_aside(AsideKind::Hook, now);
        if let Some(label) = label {
            log.asides.push(AsideLog {
                ended: None,
                ..self.point(AsideKind::Hook, label.clone())
            });
        }
    }

    /// A compaction starts (`Compacting`).
    pub(super) fn compacting(&self, log: &mut TraceLog) {
        log.asides.push(AsideLog {
            ended: None,
            compacting: true,
            context: compaction(None),
            ..self.point(AsideKind::Context, present::COMPACTING.to_string())
        });
    }

    /// A compaction ended (`Compacted`): the aside it started says so, or
    /// one of its own does.
    pub(super) fn compacted(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::Compacted {
            before,
            after,
            summary,
            ..
        } = event
        else {
            return;
        };
        let now = self.now;
        let words = present::compacted(*before, *after);
        match log
            .close_aside(AsideKind::Context, now)
            .filter(|aside| aside.compacting)
        {
            Some(aside) => {
                aside.label = words;
                aside.compacting = false;
                aside.context = compaction(summary.as_ref());
            }
            None => log.asides.push(AsideLog {
                context: compaction(summary.as_ref()),
                ..self.point(AsideKind::Context, words)
            }),
        }
    }

    /// A cut that happened at once, said by `label`: a prompt the server
    /// cut, a thought cut off or repeating, a repeating reply.
    pub(super) fn cut(&self, log: &mut TraceLog, label: String) {
        log.asides.push(self.point(AsideKind::Context, label));
    }

    /// Lulu's own message to the model (`Nudged`).
    pub(super) fn nudged(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::Nudged { kind, text, calls } = event else {
            return;
        };
        log.nudges.push(NudgeLog {
            id: self.id,
            facts: NudgeFacts {
                kind: *kind,
                text: text.clone(),
                calls: calls.clone(),
            },
            request: self.current,
            at: self.now,
        });
    }

    /// What the next request shed to fit (`Shed`), until it starts.
    pub(super) fn shed(&self, log: &mut TraceLog, event: &AgentEvent) {
        let AgentEvent::Shed {
            n,
            results,
            tokens,
            calls,
        } = event
        else {
            return;
        };
        let Self { id, now, .. } = *self;
        // The request built again (after a compaction) says it again:
        // the last stands.
        let id = log.shed.take().map_or(id, |(was, ..)| was);
        log.shed = Some((
            id,
            now,
            ShedFacts {
                request: *n,
                results: *results,
                tokens: *tokens,
                calls: calls.clone(),
            },
        ));
    }
}

/// The changes to the session `event` says, for a conversation following
/// `session` (`None`: any): a model or a setting, a kept default, the tools
/// a rebuild added, removed and changed. Nothing for any other event, or a
/// setting of another session's.
pub(super) fn changes_of(
    event: &AgentEvent,
    session: Option<&str>,
    provider: Option<&model::ProviderName>,
) -> Vec<Change> {
    let ours = |id: &str| session.is_none_or(|session| session == id);
    match event {
        AgentEvent::ModelChanged { was, is } => vec![Change::Model {
            was: was.clone(),
            is: is.clone(),
        }],
        AgentEvent::ToolsChanged {
            added,
            removed,
            changed,
        } => [
            (ToolChange::Added, added),
            (ToolChange::Removed, removed),
            (ToolChange::Changed, changed),
        ]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(how, names)| Change::Tools {
            how,
            names: names.clone(),
        })
        .collect(),
        AgentEvent::SessionSettingChanged {
            session_id,
            name,
            value,
            was,
        } if ours(session_id) => vec![Change::Setting {
            setting: SettingName::named(name),
            was: was.clone(),
            is: value.clone(),
        }],
        // A setting kept for another provider (an effort, the thinking
        // switch) is not what this session runs at, as the app's tray says.
        AgentEvent::SessionSettingKept {
            session_id,
            name,
            value,
            provider: kept_for,
        } if ours(session_id) && (kept_for.is_none() || kept_for.as_ref() == provider) => {
            vec![Change::Kept {
                setting: SettingName::named(name),
                value: value.clone(),
            }]
        }
        _ => Vec::new(),
    }
}

/// An event only a turn sends: one that arrives with no turn open has no
/// place, and is counted ([`Unplaced::OutsideTurn`]).
///
/// [`Unplaced::OutsideTurn`]: super::Unplaced::OutsideTurn
pub(super) const fn turns_own(event: &AgentEvent) -> bool {
    matches!(
        event,
        AgentEvent::TextDelta { .. }
            | AgentEvent::ThinkingDelta { .. }
            | AgentEvent::ToolStart { .. }
            | AgentEvent::ToolArgsRewritten { .. }
            | AgentEvent::ToolCalling { .. }
            | AgentEvent::StreamQuiet { .. }
            | AgentEvent::ToolProgress { .. }
            | AgentEvent::ToolEnd { .. }
            | AgentEvent::DraftRejected { .. }
            | AgentEvent::TurnIncomplete { .. }
            | AgentEvent::RequestStart { .. }
            | AgentEvent::RequestEnd { .. }
            | AgentEvent::HookRunning { label: Some(_) }
            | AgentEvent::Nudged { .. }
            | AgentEvent::Shed { .. }
            | AgentEvent::Compacting
            | AgentEvent::PromptCut { .. }
            | AgentEvent::ThinkingCut { .. }
            | AgentEvent::ThinkingRepeat { .. }
            | AgentEvent::RepeatCut { .. }
    )
}
