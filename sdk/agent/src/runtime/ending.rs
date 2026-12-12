//! How a run ends: [`Ending`], and [`close`], which journals it and tears the run down.

use capabilities_core::history;
use model::DeferredCall;

use super::incomplete::TurnIncomplete;
use super::job_news::end_one_shot_job;
use super::lifecycle::append_history_event;
use super::open_run::OpenRun;
use super::turn_history::RunMessages;
use super::{AgentError, Deps};

/// How a run ends. [`close`] journals it and tears the run down; the stage
/// that ended the run has sent its terminal events.
pub(super) enum Ending {
    /// The model's text is the answer.
    Answered,
    /// The run stopped before the model finished.
    Incomplete(TurnIncomplete),
    /// Calls wait on the caller's decision.
    Deferred(Vec<DeferredCall>),
    /// The run failed; `journal` is the line the failure leaves, if any.
    Failed { journal: Option<JournalLine> },
}

/// The line a run's end leaves in the session's journal.
pub(super) struct JournalLine {
    pub(super) kind: history::HistoryKind,
    pub(super) summary: String,
}

impl Ending {
    /// The line this ending journals, if it journals one.
    fn journal_line(self) -> Option<JournalLine> {
        match self {
            Self::Answered => Some(JournalLine {
                kind: history::HistoryKind::TurnCompleted,
                summary: "turn completed".to_string(),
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
            Self::Failed { journal } => journal,
        }
    }
}

/// End the run on `ending`: stop a one-shot run's job, journal the ending
/// and run the capabilities' `after_turn`, awaited so it completes before
/// the run returns.
pub(super) async fn close<D: Deps>(
    mut run: OpenRun<'_, D>,
    ending: Ending,
) -> Result<RunMessages, AgentError> {
    // A one-shot run ends the process with the turn: a job the model did
    // not end is stopped, with a notice.
    end_one_shot_job(&run).await;
    if let (Some(ctx), Some(line)) = (run.hook_ctx(), ending.journal_line()) {
        let mut event =
            history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, ctx.step, line.kind);
        event.summary = Some(line.summary);
        append_history_event(&ctx, event).await;
    }
    run.teardown.run().await;
    Ok(run.history.snapshot())
}
