//! How the session's last turn ended, read back from the journal: whether
//! the next message resumes it, and what `/retry` runs again.

use crate::ToolIdentity;

use super::state::{push_latest_unique, tail};
use super::{HistoryEvent, HistoryKind};

/// How the latest run of a turn ended, as the journal recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEnding {
    Completed,
    /// Tool calls await a caller's decision (a resume answers them).
    Deferred,
    /// Stopped before the model finished. `summary` is the journal's
    /// `"<reason>"` or `"<reason>: <promised>"`.
    Incomplete {
        summary: String,
    },
    /// The run failed; `summary` is the error.
    Errored {
        summary: String,
    },
    Cancelled,
}

/// The session's last turn: the question, every run that worked on it, and
/// how the latest one ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastTurn {
    /// The runs that worked on the question, oldest first: the run it was
    /// asked in, then each run that resumed it after it stopped unfinished.
    pub runs: Vec<String>,
    /// The question as its run journaled it (a summary, cut short when
    /// long); `None` when that run journaled no request.
    pub question: Option<String>,
    /// How the latest of those runs ended.
    pub ending: TurnEnding,
    /// The files those runs read, most recent last.
    pub inspected_files: Vec<String>,
    /// The call the user denied before stopping the latest run (a
    /// [`HistoryKind::ApprovalDenied`]), in words: `` `bash` call `rm -rf x` ``.
    pub denied: Option<String>,
}

impl LastTurn {
    /// Whether the turn stopped before it finished: incomplete, errored or
    /// cancelled.
    #[must_use]
    pub fn is_unfinished(&self) -> bool {
        matches!(
            self.ending,
            TurnEnding::Incomplete { .. } | TurnEnding::Errored { .. } | TurnEnding::Cancelled
        )
    }

    /// Whether automatic recovery is spent: the latest run already resumed
    /// the question and stopped incomplete again. Two strikes; nothing
    /// resumes it on its own after that.
    #[must_use]
    pub fn recovery_spent(&self) -> bool {
        self.runs.len() > 1 && matches!(self.ending, TurnEnding::Incomplete { .. })
    }
}

/// The session's last turn: the latest run that journaled an ending, with the
/// runs it resumed (followed through each [`HistoryKind::TurnRecovered`]
/// event's `target`). `None` when no run has ended yet.
#[must_use]
pub fn last_turn(events: &[HistoryEvent]) -> Option<LastTurn> {
    let (latest, ending) = events
        .iter()
        .rev()
        .find_map(|event| ending_of(event).map(|ending| (event.run_id.as_str(), ending)))?;
    let mut runs = vec![latest.to_string()];
    let mut current = latest;
    while let Some(previous) = events
        .iter()
        .find(|event| event.run_id == current && event.kind == HistoryKind::TurnRecovered)
        .and_then(|event| event.target.as_deref())
    {
        if runs.iter().any(|run| run == previous) {
            break;
        }
        runs.push(previous.to_string());
        current = previous;
    }
    runs.reverse();
    let question = events
        .iter()
        .filter(|event| event.run_id == runs[0] && event.kind == HistoryKind::UserRequest)
        .find_map(|event| event.summary.clone());
    let mut inspected = Vec::new();
    for event in events {
        if event.kind != HistoryKind::ToolCompleted || !runs.contains(&event.run_id) {
            continue;
        }
        let inspection = event
            .tool
            .as_deref()
            .and_then(ToolIdentity::parse)
            .is_some_and(ToolIdentity::is_inspection);
        if let (true, Some(path)) = (inspection, event.path.as_ref()) {
            push_latest_unique(&mut inspected, path.clone());
        }
    }
    let denied = (ending == TurnEnding::Cancelled)
        .then(|| {
            events
                .iter()
                .rev()
                .find(|event| event.kind == HistoryKind::ApprovalDenied && event.run_id == latest)
        })
        .flatten()
        .map(HistoryEvent::call_in_words);
    Some(LastTurn {
        runs,
        question,
        ending,
        inspected_files: tail(inspected),
        denied,
    })
}

/// The ending `event` records, when it is a run's terminal event.
fn ending_of(event: &HistoryEvent) -> Option<TurnEnding> {
    let summary = || event.summary.clone().unwrap_or_default();
    Some(match event.kind {
        HistoryKind::TurnCompleted => TurnEnding::Completed,
        HistoryKind::TurnDeferred => TurnEnding::Deferred,
        HistoryKind::TurnIncomplete => TurnEnding::Incomplete { summary: summary() },
        HistoryKind::TurnErrored => TurnEnding::Errored { summary: summary() },
        HistoryKind::TurnCancelled => TurnEnding::Cancelled,
        HistoryKind::UserRequest
        | HistoryKind::ToolCompleted
        | HistoryKind::TurnResumed
        | HistoryKind::FinishRejected
        | HistoryKind::StallNudged
        | HistoryKind::TurnRecovered
        | HistoryKind::ApprovalDenied => return None,
    })
}
