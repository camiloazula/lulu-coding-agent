//! How a run ends: [`Ending`], and [`close`], which sends its terminal events,
//! journals it and tears the run down.

use capabilities_core::history;
use model::DeferredCall;

use super::incomplete::TurnIncomplete;
use super::job_news::end_one_shot_job;
use super::lifecycle::append_history_event;
use super::open_run::OpenRun;
use super::turn_history::RunMessages;
use super::{AgentError, Deps, RunEvent};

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

    /// Whether the run stops a one-shot run's job as it ends. Today's
    /// behaviour; phase 4b: every ending stops it. A run that ends on a
    /// finish call, or fails before its turn starts, at its finish call or
    /// in its stream, leaves the job running.
    fn ends_one_shot_job(&self) -> bool {
        match self {
            Self::Answered { by, .. } => matches!(by, AnsweredBy::Text),
            Self::Incomplete(_) | Self::Deferred(_) => true,
            Self::Failed { at, .. } => matches!(at, FailedAt::Request | FailedAt::TextReply),
        }
    }
}

impl FailedAt {
    /// Whether the failure is the run's result (`Err`). Otherwise the run
    /// returns `Ok` with its messages, and only the `Error` event says it
    /// failed. Today's behaviour; phase 4b: every failure is `Err`.
    fn is_the_result(self) -> bool {
        matches!(self, Self::FinishCall | Self::Stream)
    }

    /// Whether the failure is told in an `Error` event. Today's behaviour: a
    /// failed stream is told only by the run's result.
    fn is_told(self) -> bool {
        !matches!(self, Self::Stream)
    }
}

/// End the run on `ending`, in this order: send its terminal events, stop a
/// one-shot run's job, journal it, and run the capabilities' `after_turn`,
/// awaited so it completes before the run returns. The one place a run
/// ends.
pub(super) async fn close<D: Deps>(
    mut run: OpenRun<'_, D>,
    ending: Ending,
) -> Result<RunMessages, AgentError> {
    let journal = ending.journal_line();
    let ends_job = ending.ends_one_shot_job();
    let failure = send_terminal_events(&run, ending).await;
    // A one-shot run ends the process with the turn: a job the model did
    // not end is stopped, with a notice.
    if ends_job {
        end_one_shot_job(&run).await;
    }
    if let (Some(ctx), Some(line)) = (run.hook_ctx(), journal) {
        let mut event =
            history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, ctx.step, line.kind);
        event.summary = Some(line.summary);
        append_history_event(&ctx, event).await;
    }
    run.teardown.run().await;
    match failure {
        Some(error) => Err(error),
        None => Ok(run.history.snapshot()),
    }
}

/// Send the events that end the run on `ending`, and give back the error
/// that is the run's result, if it fails.
async fn send_terminal_events<D: Deps>(run: &OpenRun<'_, D>, ending: Ending) -> Option<AgentError> {
    let usage = run.state.total_usage.clone();
    let last = match ending {
        Ending::Answered { output, .. } => RunEvent::FinalOutput(output),
        Ending::Incomplete(incomplete) => RunEvent::TurnIncomplete(incomplete),
        Ending::Deferred(calls) => RunEvent::Deferred(calls),
        Ending::Failed { error, at, .. } => {
            if !at.is_the_result() {
                run.events.send(RunEvent::Error(error)).await;
                return None;
            }
            if at.is_told() {
                // Told and returned: `AgentError` is not `Clone`, so the
                // event carries a twin. The one failure that is both, the
                // finish call's, is an `OutputParse`, copied variant and
                // text; any other error would be told by its text.
                let twin = match &error {
                    AgentError::OutputParse(text) => AgentError::OutputParse(text.clone()),
                    other => AgentError::OutputParse(other.to_string()),
                };
                run.events.send(RunEvent::Error(twin)).await;
            }
            return Some(error);
        }
    };
    run.events.send(last).await;
    run.events.send(RunEvent::Done { usage }).await;
    None
}
