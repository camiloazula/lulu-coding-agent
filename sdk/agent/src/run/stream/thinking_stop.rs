//! The thinking stop: what stops a stream's thinking, and what the run does
//! with a stream it stopped itself in the thinking, or for text that repeated
//! itself.

use std::ops::ControlFlow;

use crate::bundle::effort::Ceiling;

use super::StreamStop;
use crate::run::close::{Ending, LoopNext};
use crate::run::finish::log_incomplete;
use crate::run::open::open_run::OpenRun;
use crate::run::reply::Reply;
use crate::run::{Deps, RunEvent, RUN_LOOP_NAME};

/// A stream the run stopped in the thinking goes again, lowered or told
/// ([`recover_thinking_stop`]); one it stopped for repeated text goes on,
/// cut back, with the cut shown.
pub(in crate::run) async fn recover_thinking<D: Deps>(
    run: &mut OpenRun<'_, D>,
    reply: Reply,
) -> ControlFlow<LoopNext, Reply> {
    let iteration_n = run.state.iteration;
    // The model thought past its limit, or its thinking began to
    // repeat itself, and the stream was stopped: drop the half-reply
    // (nothing of it is recorded, so the history stays as it was and
    // no tool call is left half-made). Where the engine can go on
    // with less, the next request asks for a level down or for no
    // thinking, and a stop for the length lowers every request after
    // it; on any other request the same one goes again with a note,
    // and a second stop in a row ends the turn incomplete. The text it
    // streamed first is marked a draft, as a broken stream's is; a
    // call it had begun never ran.
    let thinking_stop = match &reply.stop {
        Some(StreamStop::ThinkingTooLong { thought, limit }) => Some(ThinkingStop::PastLimit {
            thought: *thought,
            limit: *limit,
        }),
        Some(StreamStop::ThinkingRepeated { thought, looped }) => Some(ThinkingStop::Repeated {
            thought: *thought,
            looped: *looped,
        }),
        Some(StreamStop::TextRepeated { .. } | StreamStop::Cut(_)) | None => None,
    };
    if let Some(stop) = thinking_stop {
        return ControlFlow::Break(
            recover_thinking_stop(run, iteration_n, stop, &reply.text).await,
        );
    }

    // The reply started repeating itself and the stream was stopped:
    // the text is already cut back to where the loop began, and the
    // reply goes on as a finished one.
    if let Some(StreamStop::TextRepeated { dropped, bytes }) = reply.stop {
        tracing::warn!(
            run_id = %run.state.run_id,
            step = iteration_n,
            dropped,
            bytes,
            "the reply repeated itself; stopped it and dropped the loop"
        );
        run.events
            .send(RunEvent::RepeatCut { dropped, bytes })
            .await;
    }
    ControlFlow::Continue(reply)
}

/// What the run did when it stopped a stream for its thinking, as the stop's
/// event names it. [`thinking_guard`] picks between the first three, for a stop
/// at its limit (at the backstop, [`Self::ReasoningOff`] where the engine has
/// the switch) and for a stop for a repeat ([`thinking_repeat_recovery`], the
/// request's own ladder); the others are what a stop turns into where the run
/// has to go on another way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingRecovery {
    /// The next request, and every one after it this turn if the stop was for
    /// the length of the thinking, asks for the effort level `to`, one below
    /// the one that was stopped: the engine takes levels and the request
    /// carried one that has a level under it.
    SteppedDown { to: &'static str },
    /// The next request, and every one after it this turn if the stop was for
    /// the length of the thinking, asks with reasoning off: the engine can
    /// turn its thinking off and the request had it on.
    ReasoningOff,
    /// The next request is the same one, with a note that the thinking was
    /// stopped: there is nothing to lower, so the model is told to act or
    /// answer. Stopped twice running, the turn ends incomplete.
    Told,
    /// This was the last stop the turn allows (the second told stop in a row,
    /// or the third that lowered the reasoning): nothing is asked again, and
    /// the turn ends incomplete.
    Ended,
    /// The request goes again as it was, with no note: the turn is asking the
    /// model for its final report, which says what to do, and the report's own
    /// request limit bounds the stops.
    Again,
}

/// The thinking, in tokens, a stream may spend before the run stops it where
/// the request has no thinking control of its own: the plan's `allowance`.
/// Only a request that asks the model to reason has one; no allowance means
/// no limit. Where the engine itself caps the thinking (`Capped`), the
/// client's count is a backstop for an engine that ignores the cap, and it
/// counts bytes, not tokens: it waits half as long again, so a stream the
/// engine kept to its cap is not cut by a count that ran high.
fn thinking_limit(reasoning: Option<&model::Reasoning>, allowance: usize) -> Option<usize> {
    match reasoning? {
        model::Reasoning::Capped { tokens: limit, .. } => Some(limit.saturating_add(limit / 2)),
        reasoning if reasoning.is_on() => Some(allowance),
        _ => None,
    }
    .filter(|limit| *limit > 0)
}

/// What the request's engine can do about thinking, as the model reports it:
/// the profile's off switch, and the step of the level the request carries
/// ([`model::Model::effort_step`]).
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::run) struct ThinkingFacts {
    /// The engine can turn its thinking off on its own.
    pub(in crate::run) off_switch: bool,
    /// The level the request carries really goes on the wire, and the level
    /// under it: `None` where no level is sent or the request has none.
    pub(in crate::run) step: Option<model::EffortStep>,
}

/// What stops a stream's thinking, and how the run goes on after: the limit
/// in tokens (`None` for no length limit; the repeat watch is armed whatever
/// it is), the recovery from a stop at that limit, and the recovery from a
/// stop for a thought that repeated itself ([`ThinkingGuard`]).
///
/// Where the engine controls the thinking, the run adds no cut of its own:
/// a `Capped` request is held to half as long again as its cap, and a request
/// whose effort level really goes on the wire (`facts.step`) to the backstop
/// below. The person's `reasoning_budget` is the one exception, since an
/// engine that takes no budget cannot enforce it: an effort request is cut at
/// it (the plan's allowance) on any engine. A request for an effort the engine
/// ignores is cut at the plan's allowance where a re-ask can differ (the
/// engine has an off switch), as a fallback. After a stop at the allowance, an
/// effort request goes one level down where the model has one
/// ([`ThinkingRecovery::SteppedDown`]), else with reasoning off where the
/// engine has the switch ([`ThinkingRecovery::ReasoningOff`]), else it is
/// told ([`ThinkingRecovery::Told`]); a `Capped` request never steps down a
/// level, it goes off or is told. Any other request (reasoning off, or none)
/// has only the backstop, and is told.
///
/// The backstop is three quarters of the plan's whole reply for the kind of
/// request ([`capabilities_core::budget::WindowPlan::thinking_backstop`]),
/// or the request's own `max_tokens` where that is less: the engine's own
/// length limit is the whole reply, and lulu counts thinking at bytes over
/// four, so a backstop at `max_tokens` was never reached first, and the
/// stream ended at the length limit with no answer said. Only an engine that
/// runs on past it is cut, which is the case that would otherwise end in
/// nothing said. The backstop is reached first only while the engine's own
/// count is at least three bytes a token (a quarter held back, over a count of
/// four bytes a token): text that runs at two or three bytes a token, such as
/// Chinese, Japanese or Korean, may still reach the engine's length limit
/// first. It is not the thinking room `max_tokens` leaves beyond the answer's,
/// and not three quarters of a `max_tokens` that has shrunk: late in a turn
/// `max_tokens` shrinks to little more than the answer's room, and a healthy
/// thought that fits (with a short call after it) must not be cut. A request
/// with no `max_tokens` has no length limit. What stops a thought before the
/// backstop is the repeat watch.
///
/// A `Capped` request has half as long again as its cap if that is more than
/// the backstop, as [`thinking_limit`] allows it, since the count is of bytes,
/// not tokens. A cap near the request's `max_tokens` therefore has a limit
/// past `max_tokens`, which the engine's own length limit reaches first: the
/// run adds no cut there, and the stream ends at the length limit, which the
/// answer nudge takes up.
///
/// A stop at the backstop turns the reasoning off where the engine has the
/// switch and the request had it on ([`ThinkingRecovery::ReasoningOff`]),
/// whatever level is below: a thought that ran past three quarters of the
/// whole reply is not cured by a level down. Where the engine has no switch
/// the recovery is the one a stop at the allowance has. The person's
/// `reasoning_budget` may be more than the backstop (a budget on top of a
/// large answer's room): the limit is then the lesser of the two, the
/// backstop, and the stop at it is a stop at the backstop. An allowance under
/// the backstop is the limit as it was.
pub(in crate::run) fn thinking_guard(
    reasoning: Option<&model::Reasoning>,
    facts: ThinkingFacts,
    plan: &capabilities_core::budget::WindowPlan,
    max_tokens: Option<u32>,
) -> ThinkingGuard {
    let slack = match reasoning {
        Some(model::Reasoning::Capped { tokens: limit, .. }) => {
            Some(limit.saturating_add(limit / 2))
        }
        _ => None,
    };
    let reasoning_on = reasoning.is_some_and(model::Reasoning::is_on);
    // The plan's share is of its whole reply; a plan with no reply leaves the
    // request's own `max_tokens` as it was.
    let planned = Some(plan.thinking_backstop(reasoning_on)).filter(|tokens| *tokens > 0);
    let backstop = max_tokens
        .map(|max| max as usize)
        .map(|max| planned.map_or(max, |planned| max.min(planned)))
        .into_iter()
        .chain(slack)
        .max()
        .filter(|limit| *limit > 0);
    let allowance = Some(plan.reasoning_allowance).filter(|tokens| *tokens > 0);
    let repeat_recovery = thinking_repeat_recovery(reasoning, facts);
    let (limit, recovery) = match reasoning {
        Some(model::Reasoning::Capped { .. }) if facts.off_switch => (
            thinking_limit(reasoning, plan.reasoning_allowance).or(backstop),
            ThinkingRecovery::ReasoningOff,
        ),
        Some(reasoning)
            if reasoning.is_on() && !matches!(reasoning, model::Reasoning::Capped { .. }) =>
        {
            let cut_here = if plan.reasoning_budget_set {
                // The person's budget: sent where the engine takes it, and
                // held here where it cannot.
                true
            } else {
                // Only a fallback: nothing on the wire controls the thinking,
                // and a re-ask can differ.
                facts.step.is_none() && repeat_recovery != ThinkingRecovery::Told
            };
            match allowance.filter(|_| cut_here) {
                // An allowance past the backstop (a budget of more than the
                // plan's share of the reply) is never reached before the
                // backstop: the backstop is the limit, and what it is
                // stopped with the backstop's.
                Some(allowed) if backstop.is_none_or(|backstop| allowed <= backstop) => {
                    (Some(allowed), repeat_recovery)
                }
                _ if facts.off_switch && backstop.is_some() => {
                    (backstop, ThinkingRecovery::ReasoningOff)
                }
                _ => (backstop, repeat_recovery),
            }
        }
        _ => (backstop, ThinkingRecovery::Told),
    };
    ThinkingGuard {
        limit,
        recovery,
        repeat_recovery,
    }
}

/// What [`thinking_guard`] says of a request: where its thinking is stopped,
/// and how the run goes on after a stop for each reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) struct ThinkingGuard {
    /// The limit in tokens: `None` for no length limit.
    pub(in crate::run) limit: Option<usize>,
    /// The recovery from a stop at [`Self::limit`].
    pub(in crate::run) recovery: ThinkingRecovery,
    /// The recovery from a stop for a thought that repeated itself, which is
    /// the request's own ladder ([`thinking_repeat_recovery`]) whatever the
    /// limit's recovery is.
    pub(in crate::run) repeat_recovery: ThinkingRecovery,
}

/// How the run goes on after a stop that is no cut at a length (the
/// thinking began to repeat itself), and after a cut at the allowance: the
/// request's own ladder. An effort request goes one level down where the
/// model has one ([`ThinkingRecovery::SteppedDown`]), else with reasoning off
/// where the engine has the switch ([`ThinkingRecovery::ReasoningOff`]), else
/// it is told; a `Capped` request goes off or is told, and any other request
/// is told.
pub(in crate::run) fn thinking_repeat_recovery(
    reasoning: Option<&model::Reasoning>,
    facts: ThinkingFacts,
) -> ThinkingRecovery {
    match reasoning {
        Some(model::Reasoning::Capped { .. }) if facts.off_switch => ThinkingRecovery::ReasoningOff,
        Some(reasoning)
            if reasoning.is_on() && !matches!(reasoning, model::Reasoning::Capped { .. }) =>
        {
            match facts.step.and_then(|step| step.below) {
                Some(to) => ThinkingRecovery::SteppedDown { to },
                None if facts.off_switch => ThinkingRecovery::ReasoningOff,
                None => ThinkingRecovery::Told,
            }
        }
        _ => ThinkingRecovery::Told,
    }
}

/// Why the run stopped a stream while the model was thinking: both are
/// recovered the same way ([`recover_thinking_stop`], or
/// [`tell_thinking_stopped`] where [`thinking_guard`] says so) and
/// named apart.
#[derive(Debug, Clone, Copy)]
enum ThinkingStop {
    /// The thinking passed the request's limit after `thought` tokens.
    PastLimit { thought: usize, limit: usize },
    /// The thinking began to repeat itself after `thought` tokens, `looped`
    /// of them the block coming round.
    Repeated { thought: usize, looped: usize },
}

impl ThinkingStop {
    /// What the model is told when its thinking was stopped and the same
    /// request goes again ([`crate::NudgeKind::ThinkingStopped`]). `kept`:
    /// the stopped reply continues one cut at the length limit, whose text
    /// stands, so the note says that of the thinking only.
    fn note(self, kept: bool) -> String {
        let why = match self {
            Self::Repeated { .. } => "its thinking repeated the same passage over and over".into(),
            Self::PastLimit { thought, .. } => {
                format!("it thought for about {thought} tokens without a tool call or an answer")
            }
        };
        if kept {
            format!(
                "Your last reply was stopped: {why}, and none of that thinking was kept. What \
                 you wrote before it stands. Do not go over it again. Make the next tool call \
                 now, or finish your answer."
            )
        } else {
            format!(
                "Your last reply was stopped: {why}, and none of it was kept. Do not go over it \
                 again. Make the next tool call now, or give your answer."
            )
        }
    }
}

/// A stream was stopped while the model was thinking (`stop` says why):
/// go on as `thinking_guard` said for the request that was stopped at its
/// limit (`last_thinking_recovery`), or as [`thinking_repeat_recovery`] said
/// for one that repeated itself (`last_repeat_recovery`): go round again, or
/// end the turn.
///
/// Where the request can ask for less (a level down, or no reasoning) the
/// next request of this step does; a stop for the length of the thinking
/// ([`ThinkingStop::PastLimit`]) lowers every request after it this turn
/// too (`thinking_ceiling`), as the same request asked again would only be
/// stopped again, while a loop-guard stop ([`ThinkingStop::Repeated`]) is
/// of that thought alone and lowers the next request only. Nothing is said
/// to the model. The third such stop in a turn ends it incomplete
/// ([`crate::run::THINKING_STOP_LIMIT`]): lowering is not a cure for a model
/// that cannot stop thinking. While the turn is asked for its final
/// report the stops are not counted: the report's own request limit bounds
/// them. A request that cannot ask for less is told instead
/// ([`tell_thinking_stopped`]).
async fn recover_thinking_stop<D: Deps>(
    run: &mut OpenRun<'_, D>,
    step: u32,
    stop: ThinkingStop,
    drafted: &str,
) -> LoopNext {
    let recovery = match stop {
        ThinkingStop::PastLimit { .. } => run.state.request.last_thinking_recovery,
        ThinkingStop::Repeated { .. } => run.state.request.last_repeat_recovery,
    };
    let lowered = match recovery {
        ThinkingRecovery::SteppedDown { to } => Ceiling::Level(to),
        ThinkingRecovery::ReasoningOff => Ceiling::Off,
        _ => return tell_thinking_stopped(run, step, stop, drafted).await,
    };
    if run.state.report.reporting.is_none() {
        run.state.budgets.thinking_stops += 1;
        if run.state.budgets.thinking_stops >= crate::run::THINKING_STOP_LIMIT {
            // Not a cut counted with the others: calls cut before it
            // would turn the reason into the mixed `CutOff`.
            return LoopNext::End(
                end_on_thinking_stop(
                    run,
                    step,
                    stop,
                    drafted,
                    crate::run::reply::incomplete::IncompleteReason::ThinkingStopped,
                )
                .await,
            );
        }
    }
    let scale = run
        .runner
        .effort
        .as_ref()
        .map_or(&[][..], |effort| effort.values.as_slice());
    match stop {
        ThinkingStop::PastLimit { .. } => {
            run.state.request.thinking_ceiling =
                run.state.request.thinking_ceiling.lower_of(lowered, scale);
        }
        ThinkingStop::Repeated { .. } => {
            run.state.request.once_ceiling =
                run.state.request.once_ceiling.lower_of(lowered, scale);
        }
    }
    run.state.request.tool_choice = run.state.request.last_tool_choice;
    name_thinking_stop(run, step, stop, recovery, drafted).await;
    LoopNext::Again
}

/// A stream was stopped while the model was thinking on a request that
/// cannot ask for less (the engine has no level under this one and no off
/// switch, or the request already had it off): the same request goes
/// again, with a note that its thinking was stopped and none of it kept
/// ([`crate::NudgeKind::ThinkingStopped`]). Nothing of the half-reply is
/// recorded; an assistant message that says so stands where it was, so
/// that the note is not a second user message in a row. A second stop in
/// a row ends the turn incomplete, with the results of the calls that ran
/// kept. While the turn is asked for its final report nothing is counted
/// and nothing is added: the request goes again as it was, and the
/// report's own request limit bounds it.
async fn tell_thinking_stopped<D: Deps>(
    run: &mut OpenRun<'_, D>,
    step: u32,
    stop: ThinkingStop,
    drafted: &str,
) -> LoopNext {
    // The request that was stopped goes again as it was.
    run.state.request.tool_choice = run.state.request.last_tool_choice;
    run.state.request.once_ceiling = run.state.request.last_once_ceiling;
    if run.state.report.reporting.is_some() {
        name_thinking_stop(run, step, stop, ThinkingRecovery::Again, drafted).await;
        return LoopNext::Again;
    }
    let reason = run
        .state
        .budgets
        .count_cut(crate::run::reply::incomplete::IncompleteReason::ThinkingStopped);
    if run.state.budgets.cuts_in_a_row >= crate::run::CUT_REPLY_LIMIT {
        return LoopNext::End(end_on_thinking_stop(run, step, stop, drafted, reason).await);
    }
    name_thinking_stop(run, step, stop, ThinkingRecovery::Told, drafted).await;
    run.history
        .push(model::Message::assistant_text(model::NO_OUTPUT));
    crate::run::finish::nudge(
        run,
        crate::NudgeKind::ThinkingStopped,
        stop.note(!run.state.carried.continued_text.is_empty()),
    )
    .await;
    LoopNext::Again
}

/// The thinking was stopped once too often: name the stop and end the
/// turn incomplete for `reason`, the results of the calls that ran kept.
async fn end_on_thinking_stop<D: Deps>(
    run: &mut OpenRun<'_, D>,
    step: u32,
    stop: ThinkingStop,
    drafted: &str,
    reason: crate::run::reply::incomplete::IncompleteReason,
) -> Ending {
    name_thinking_stop(run, step, stop, ThinkingRecovery::Ended, drafted).await;
    let ending = crate::run::TurnIncomplete {
        reason,
        promised: String::new(),
        recovery_spent: run.state.recovering,
    };
    Ending::Incomplete(log_incomplete(run, ending))
}

/// Log a thinking stop, mark the text the stream showed first a draft,
/// and send the event that names it.
async fn name_thinking_stop<D: Deps>(
    run: &OpenRun<'_, D>,
    step: u32,
    stop: ThinkingStop,
    recovery: ThinkingRecovery,
    drafted: &str,
) {
    let then = match recovery {
        ThinkingRecovery::SteppedDown { .. } => "asking again at a lower effort",
        ThinkingRecovery::ReasoningOff => "asking again without reasoning",
        ThinkingRecovery::Told => "asking again with a note",
        ThinkingRecovery::Ended => "ending the turn",
        ThinkingRecovery::Again => "asking again",
    };
    match stop {
        ThinkingStop::PastLimit { thought, limit } => tracing::warn!(
            run_id = %run.state.run_id,
            step,
            thought,
            limit,
            "the model thought past its limit; {then}"
        ),
        ThinkingStop::Repeated { thought, looped } => tracing::warn!(
            run_id = %run.state.run_id,
            step,
            thought,
            looped,
            "the model's thinking repeated itself; {then}"
        ),
    }
    if !drafted.trim().is_empty() {
        run.events
            .send(RunEvent::FinishRejected {
                capability: RUN_LOOP_NAME.to_string(),
                reason: "the reply was stopped while the model was still thinking".to_string(),
                // This stream's text only: an earlier part of the reply
                // (continued after the length limit) is kept.
                draft_bytes: Some(drafted.len()),
            })
            .await;
    }
    let event = match stop {
        ThinkingStop::PastLimit { thought, limit } => RunEvent::ThinkingCut {
            thought,
            limit,
            recovery,
        },
        ThinkingStop::Repeated { thought, looped } => RunEvent::ThinkingRepeat {
            thought,
            looped,
            recovery,
        },
    };
    run.events.send(event).await;
}

#[cfg(test)]
mod tests {
    use model::Reasoning;

    use super::thinking_limit;

    /// Which requests have a thinking limit, and what it is.
    #[test]
    fn only_a_request_that_reasons_has_a_limit() {
        let effort = Reasoning::Effort("high".into());
        assert_eq!(thinking_limit(Some(&effort), 2_000), Some(2_000));
        assert_eq!(thinking_limit(Some(&Reasoning::Off), 2_000), None);
        assert_eq!(thinking_limit(None, 2_000), None);
        // No allowance, no limit.
        assert_eq!(thinking_limit(Some(&effort), 0), None);
        // An engine that caps the thinking itself is given half as long again.
        assert_eq!(
            thinking_limit(Some(&Reasoning::capped(2_000)), 2_000),
            Some(3_000)
        );
        assert_eq!(thinking_limit(Some(&Reasoning::capped(0)), 2_000), None);
    }
}
