//! One run, open: [`OpenRun`], what the run loop and its stages share from the
//! turn's start to its end.

use std::sync::Arc;

use capabilities_core::jobs::JobBoard;
use capabilities_core::CapabilityContext;
use model::{CallDecision, Part, ToolDef};

use super::context::hook_ctx;
use super::event_sink::Events;
use super::lifecycle::AfterTurnGuard;
use super::output_spec::OutputSpec;
use super::run_state::RunState;
use super::turn_history::TurnHistory;
use super::{Deps, RunnerCore};

/// One run, open: what the loop and its stages share.
///
/// Fields drop in the order they are declared: `teardown` comes first, so a
/// run dropped before its end (cancelled) drops its after-turn guard while
/// the event channel and the deps are still alive, as when they were the
/// loop's parameters.
pub(super) struct OpenRun<'r, D> {
    /// The capabilities' `after_turn`, run once when the run ends.
    pub(super) teardown: AfterTurnGuard,
    pub(super) runner: &'r RunnerCore<D>,
    pub(super) deps: D,
    pub(super) events: Events,
    pub(super) state: RunState,
    pub(super) history: TurnHistory,
    /// Fixed for the run: the tool definitions, their size in tokens, the
    /// output spec.
    pub(super) tools: RunTools,
}

/// What a run offers the model, fixed for the run.
pub(super) struct RunTools {
    pub(super) defs: Vec<ToolDef>,
    /// The definitions' size in tokens, computed once: the proactive budget
    /// check re-estimates the request on every iteration (and possibly
    /// several times per iteration while shedding), and re-serializing every
    /// tool's JSON schema each time was the dominant cost of that check.
    pub(super) tokens: usize,
    pub(super) output: OutputSpec,
}

impl<D: Deps> OpenRun<'_, D> {
    /// The hook context of this moment: the session, the run, the iteration
    /// and the usage so far.
    pub(super) fn hook_ctx(&self) -> Option<CapabilityContext> {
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
    pub(super) fn job_board(&self) -> Option<Arc<JobBoard>> {
        let context = self.hook_ctx()?;
        JobBoard::existing(&context.session_state)
    }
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
pub(super) enum RunInput {
    /// Answer a new user message, resuming an unfinished turn when
    /// `recovery` says so.
    Prompt {
        text: String,
        images: Vec<Part>,
        recovery: Option<Recovery>,
    },
    /// Resume the deferred tool calls the history ends on, with the caller's
    /// decisions (see [`super::resume`]).
    Resume(Vec<CallDecision>),
}
