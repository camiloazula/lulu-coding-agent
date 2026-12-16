//! One run, open: [`OpenRun`], what the run loop and its stages share from the
//! turn's start to its end.

use std::sync::Arc;

use capabilities_core::jobs::JobBoard;
use capabilities_core::CapabilityContext;
use model::{CallDecision, Message, Part, ToolDef};

use super::{start_turn, TurnOpening, TurnStart};
use crate::run::api::context::{
    all_tool_defs, caller_run_id, hook_ctx, last_sent_for, request_count_for,
};
use crate::run::api::output_spec::OutputSpec;
use crate::run::api::resume::{plan_resume, ResumePlan};
use crate::run::close::{close, RunOutcome};
use crate::run::event::sink::Events;
use crate::run::hooks::lifecycle::AfterTurnGuard;
use crate::run::run_history::RunHistory;
use crate::run::state::{Advertised, RunState};
use crate::run::{Deps, RunError, RunnerCore};

/// One run, open: what the loop and its stages share.
///
/// Fields drop in the order they are declared: `teardown` comes first, so a
/// run dropped before its end (cancelled) drops its after-turn guard while
/// the event channel and the deps are still alive, as when they were the
/// loop's parameters.
pub(in crate::run) struct OpenRun<'r, D> {
    /// The capabilities' `after_turn`, run once when the run ends.
    pub(in crate::run) teardown: AfterTurnGuard,
    pub(in crate::run) runner: &'r RunnerCore<D>,
    pub(in crate::run) deps: D,
    pub(in crate::run) events: Events,
    pub(in crate::run) state: RunState,
    pub(in crate::run) history: RunHistory,
    /// Fixed for the run: the tool definitions, their size in tokens, the
    /// output spec.
    pub(in crate::run) tools: RunTools,
}

/// What a run offers the model, fixed for the run.
pub(in crate::run) struct RunTools {
    pub(in crate::run) defs: Vec<ToolDef>,
    /// The definitions' size in tokens, computed once: the proactive budget
    /// check re-estimates the request on every iteration (and possibly
    /// several times per iteration while shedding), and re-serializing every
    /// tool's JSON schema each time was the dominant cost of that check.
    pub(in crate::run) tokens: usize,
    pub(in crate::run) output: OutputSpec,
}

impl<D: Deps> OpenRun<'_, D> {
    /// The hook context of this moment: the session, the run, the iteration
    /// and the usage so far.
    pub(in crate::run) fn hook_ctx(&self) -> Option<CapabilityContext> {
        hook_ctx(
            self.runner,
            &self.deps,
            self.state.iteration,
            &self.state.total_usage,
            &self.state.run_id,
        )
    }

    /// The session's job board, once it has had a job. A run with no
    /// capabilities has none.
    pub(in crate::run) fn job_board(&self) -> Option<Arc<JobBoard>> {
        let context = self.hook_ctx()?;
        JobBoard::existing(&context.session.state)
    }
}

/// What a run starts from: the caller's deps, what it is asked, the
/// conversation it continues, where its events go and what its output is.
pub(in crate::run) struct RunStart<D> {
    pub(in crate::run) deps: D,
    pub(in crate::run) input: RunInput,
    pub(in crate::run) history: Vec<Message>,
    pub(in crate::run) events: Events,
    pub(in crate::run) output: OutputSpec,
}

/// A run as [`open`] leaves it.
pub(in crate::run) enum Opened<'r, D> {
    /// Open, with the deferred calls a resumed run runs before its first
    /// request.
    Started(Box<OpenRun<'r, D>>, Option<ResumePlan>),
    /// Ended before its first request (a capability refused to start the
    /// turn): `close` ran, and this is the run's result.
    Ended(Result<RunOutcome, RunError>),
}

/// Open a run: check a resume against the history, set up the run's state,
/// start the turn (journal its opening, arm the teardown, fire
/// `before_turn`) and fix the tools it offers. An invalid resume is an
/// error before anything starts: it fires no hook and appends nothing.
pub(in crate::run) async fn open<D: Deps>(
    runner: &RunnerCore<D>,
    start: RunStart<D>,
) -> Result<Opened<'_, D>, RunError> {
    let RunStart {
        deps,
        input,
        history,
        events,
        output,
    } = start;
    // A resume is checked against the history before anything starts: an
    // invalid one fires no hook and appends nothing.
    let (opening, resume) = match &input {
        RunInput::Prompt {
            text,
            images,
            recovery,
        } => (
            TurnOpening::Prompt {
                text,
                images: images.clone(),
                recovery: recovery.as_ref(),
            },
            None,
        ),
        RunInput::Resume(decisions) => {
            let plan = plan_resume(&history, decisions.clone())?;
            let summary = format!(
                "{} decision(s) for {} deferred tool call(s)",
                plan.decisions.len(),
                plan.calls.len()
            );
            (TurnOpening::Resume { summary }, Some(plan))
        }
    };
    // Structured runs advertise a synthetic finish tool and receive a
    // bounded schema-repair budget. This decision is fixed for the run.
    let use_structured = output.finish.is_some();
    let valid_tool_names = runner
        .tools
        .iter()
        .map(|tool| tool.def.name.clone())
        .collect();
    let mut state = RunState::new(
        caller_run_id(runner, &deps).unwrap_or_else(crate::bundle::tool_offload::new_run_id),
        valid_tool_names,
        use_structured,
        runner.max_repair_attempts,
    );
    state.sent.request_count = request_count_for(runner, &deps);
    state.sent.last_sent = last_sent_for(runner, &deps);
    // Jobs that ended before this run began are no change in it.
    let board = hook_ctx(runner, &deps, 0, &state.total_usage, &state.run_id)
        .and_then(|context| JobBoard::existing(&context.session.state));
    if let Some(board) = board {
        state.seen_calls.jobs_ended(board.ended());
    }
    // A resumed turn is the second strike if it stops again. When the
    // message continues the old turn, it owes an action too: its first
    // request requires a call.
    if let RunInput::Prompt {
        recovery: Some(recovery),
        ..
    } = &input
    {
        state.recovering = true;
        state.own_runs.extend(recovery.runs.iter().cloned());
        if recovery.requires_call {
            state.request.tool_choice = model::ToolChoice::Required;
        }
    }
    let (history, teardown, refused) =
        match start_turn(runner, &deps, opening, history, &state.run_id).await {
            TurnStart::Started {
                history,
                after_turn_guard,
            } => (history, after_turn_guard, None),
            TurnStart::Aborted {
                history,
                after_turn_guard,
                ending,
            } => (history, after_turn_guard, Some(ending)),
        };

    let defs = all_tool_defs(runner, output.finish.as_ref().map(|finish| &finish.def));
    // Until a request is built, the tools it will advertise are the ones
    // not deferred (a resumed run runs its calls before the first).
    state.advertised = Advertised::before_the_first_request(&defs);
    let tokens = model::estimate::tooldefs_tokens(&defs);
    let run = OpenRun {
        teardown,
        runner,
        deps,
        events,
        state,
        history,
        tools: RunTools {
            defs,
            tokens,
            output,
        },
    };
    // A capability refused to start the turn: it ends here, before any
    // request.
    if let Some(ending) = refused {
        return Ok(Opened::Ended(close(run, ending).await));
    }
    Ok(Opened::Started(Box::new(run), resume))
}

/// How a prompt run resumes the session's unfinished last turn. The
/// conversation layer builds it from the journal; the run puts `preamble`
/// ahead of the user's message, journals
/// [`capabilities_core::history::HistoryKind::TurnRecovered`], requires a
/// tool call on its first request when `requires_call` says the message
/// continues the old one, and marks an incomplete ending as the second
/// strike.
#[derive(Debug, Clone)]
pub(crate) struct Recovery {
    /// What the model reads before the user's message: a note on how the
    /// unfinished turn ended, and its question restated.
    pub(crate) preamble: String,
    /// The question it restates, as journaled.
    pub(crate) question: String,
    /// The run it resumes.
    pub(crate) resumes: String,
    /// Every run of the unfinished turn, `resumes` last: what they started
    /// (a job a failed turn left running) is this run's own news.
    pub(crate) runs: Vec<String>,
    /// The question's images, sent again with it.
    pub(crate) images: Vec<Part>,
    /// The new message continues the old one, so the first request requires
    /// a tool call; any other message leaves the choice to the model.
    pub(crate) requires_call: bool,
}

/// What a run is asked to do.
#[derive(Debug)]
pub(in crate::run) enum RunInput {
    /// Answer a new user message, resuming an unfinished turn when
    /// `recovery` says so.
    Prompt {
        text: String,
        images: Vec<Part>,
        recovery: Option<Recovery>,
    },
    /// Resume the deferred tool calls the history ends on, with the caller's
    /// decisions (see [`crate::run::api::resume`]).
    Resume(Vec<CallDecision>),
}
