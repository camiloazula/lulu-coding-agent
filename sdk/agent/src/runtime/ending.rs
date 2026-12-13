//! How a run ends: [`Ending`], and [`close`], which sends its terminal events,
//! journals it, tears the run down and returns its [`RunOutcome`].

use capabilities_core::history;
use model::{DeferredCall, Usage};

use super::incomplete::TurnIncomplete;
use super::job_news::end_one_shot_job;
use super::lifecycle::append_history_event;
use super::open_run::OpenRun;
use super::turn_history::RunMessages;
use super::{AgentError, Deps, RunEnd, RunEvent};

/// How a run ends. [`close`] turns it into the terminal events, the
/// journal line and the run's result.
pub(super) enum Ending {
    /// The run has its output: a text answer, or a finish call's.
    Answered {
        output: serde_json::Value,
        by: AnsweredBy,
    },
    /// The run stopped before the model finished.
    Incomplete(TurnIncomplete),
    /// Calls wait on the caller's decision.
    Deferred(Vec<DeferredCall>),
    /// The run failed `at` some point; `journal` is the line the failure
    /// leaves, if any.
    Failed {
        error: AgentError,
        at: FailedAt,
        journal: Option<JournalLine>,
    },
}

/// What a run that did not fail returns: how it ended, with its output as
/// JSON (the caller decodes it as its output type), the conversation it ended
/// with, and what it spent.
pub(super) struct RunOutcome {
    pub(super) end: RunEnd<serde_json::Value>,
    pub(super) messages: RunMessages,
    pub(super) usage: Usage,
}

/// How one iteration of the loop leaves it. The only exit type in `runtime/`:
/// a stage that either leaves the loop or hands a value to the next stage
/// returns `ControlFlow<LoopStep, T>`.
pub(super) enum LoopStep {
    /// Go round again: the stage left what the next request needs.
    Again,
    /// The run ends on this.
    End(Ending),
}

/// What gave a run its output.
#[derive(Clone, Copy)]
pub(super) enum AnsweredBy {
    /// The model's text reply.
    Text,
    /// A structured run's finish call (`_return_output`).
    FinishCall,
}

/// Where a run failed.
#[derive(Clone, Copy)]
pub(super) enum FailedAt {
    /// A capability's `before_turn` refused to start the turn.
    BeforeTurn,
    /// The request could not be built: too large to send, or the
    /// `before_request` hooks left it invalid.
    Request,
    /// The reply was text where an output was required.
    TextReply,
    /// The finish call's output was invalid, with no repair left.
    FinishCall,
    /// The model's stream failed.
    Stream,
}

/// The line a run's end leaves in the session's journal.
#[derive(Clone)]
pub(super) struct JournalLine {
    pub(super) kind: history::HistoryKind,
    pub(super) summary: String,
}

impl Ending {
    /// The run failed `at` some point with `error`, which is its journal
    /// line too.
    pub(super) fn failed(error: AgentError, at: FailedAt) -> Self {
        let journal = JournalLine {
            kind: history::HistoryKind::TurnErrored,
            summary: error.to_string(),
        };
        Self::Failed {
            error,
            at,
            journal: Some(journal),
        }
    }

    /// The line this ending journals, if it journals one.
    fn journal_line(&self) -> Option<JournalLine> {
        match self {
            Self::Answered {
                by: AnsweredBy::Text,
                ..
            } => Some(JournalLine {
                kind: history::HistoryKind::TurnCompleted,
                summary: "turn completed".to_string(),
            }),
            Self::Answered {
                by: AnsweredBy::FinishCall,
                ..
            } => Some(JournalLine {
                kind: history::HistoryKind::TurnCompleted,
                summary: "structured output accepted".to_string(),
            }),
            Self::Incomplete(incomplete) => Some(JournalLine {
                kind: history::HistoryKind::TurnIncomplete,
                summary: incomplete.summary(),
            }),
            Self::Deferred(calls) => {
                let names = calls
                    .iter()
                    .map(|call| call.tool_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(JournalLine {
                    kind: history::HistoryKind::TurnDeferred,
                    summary: format!("{} tool call(s) await a decision: {names}", calls.len()),
                })
            }
            Self::Failed { journal, .. } => journal.clone(),
        }
    }
}

impl FailedAt {
    /// Whether the failure is told in an `Error` event as well as returned.
    /// A failed stream is told only by the run's result.
    fn is_told(self) -> bool {
        !matches!(self, Self::Stream)
    }
}

/// The copy of `error` an `Error` event carries when the run also returns
/// `error`: `AgentError` is not `Clone`. Every variant is copied as it is
/// but a model error, which only a failed stream ends on, and a failed
/// stream is not told; were one told, it would go as its text.
fn told_copy(error: &AgentError) -> AgentError {
    match error {
        AgentError::Capability(text) => AgentError::Capability(text.clone()),
        AgentError::Budget(text) => AgentError::Budget(text.clone()),
        AgentError::OutputParse(text) => AgentError::OutputParse(text.clone()),
        AgentError::TaskJoin(text) => AgentError::TaskJoin(text.clone()),
        AgentError::Resume(text) => AgentError::Resume(text.clone()),
        AgentError::IterationCap { max_iterations } => AgentError::IterationCap {
            max_iterations: *max_iterations,
        },
        AgentError::RepeatLoop { streak } => AgentError::RepeatLoop { streak: *streak },
        AgentError::Model(_) => AgentError::Capability(error.to_string()),
    }
}

/// End the run on `ending`, in this order: send its terminal events, stop a
/// one-shot run's job, journal it, and run the capabilities' `after_turn`,
/// awaited so it completes before the run returns. Then return how it ended,
/// or its error if it failed. The one place a run ends.
pub(super) async fn close<D: Deps>(
    mut run: OpenRun<'_, D>,
    ending: Ending,
) -> Result<RunOutcome, AgentError> {
    let journal = ending.journal_line();
    let usage = run.state.total_usage.clone();
    let end = send_terminal_events(&run, ending, &usage).await;
    // A one-shot run ends the process with the turn, however the turn
    // ends: a job the model did not end is stopped, with a notice.
    end_one_shot_job(&run).await;
    if let (Some(ctx), Some(line)) = (run.hook_ctx(), journal) {
        let mut event =
            history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, ctx.step, line.kind);
        event.summary = Some(line.summary);
        append_history_event(&ctx, event).await;
    }
    run.teardown.run().await;
    Ok(RunOutcome {
        end: end?,
        messages: run.history.snapshot(),
        usage,
    })
}

/// Send the events that end the run on `ending`, the last `Done` with
/// `usage`, and give back how it ended, or its error if it failed.
async fn send_terminal_events<D: Deps>(
    run: &OpenRun<'_, D>,
    ending: Ending,
    usage: &Usage,
) -> Result<RunEnd<serde_json::Value>, AgentError> {
    let (last, end) = match ending {
        Ending::Answered { output, .. } => (
            RunEvent::FinalOutput(output.clone()),
            RunEnd::Output(output),
        ),
        Ending::Incomplete(incomplete) => (
            RunEvent::TurnIncomplete(incomplete.clone()),
            RunEnd::Incomplete(incomplete),
        ),
        Ending::Deferred(calls) => (RunEvent::Deferred(calls.clone()), RunEnd::Deferred(calls)),
        // A failed run returns its error, wherever it failed, and tells it
        // in an `Error` event first unless its stream failed.
        Ending::Failed { error, at, .. } => {
            if at.is_told() {
                run.events.send(RunEvent::Error(told_copy(&error))).await;
            }
            return Err(error);
        }
    };
    run.events.send(last).await;
    run.events
        .send(RunEvent::Done {
            usage: usage.clone(),
        })
        .await;
    Ok(end)
}
