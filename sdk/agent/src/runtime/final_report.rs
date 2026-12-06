//! The turn's last request when it runs out: the step limit, or a model that
//! keeps sending calls the guards refuse. Ending the turn there threw away
//! everything it had found (the audit of a 27 minute turn that ended with
//! nothing but `<turn_errored>`), so the model is asked, with a message at the
//! end of the request, to say what it found and did and what is left. That
//! report is the turn's last message and the turn is recorded incomplete
//! ([`IncompleteReason::IterationCap`], [`IncompleteReason::RepeatLoop`]).
//!
//! The request keeps the tool schemas: taking them out would change the start
//! of the request and the engine would read the whole conversation again. A
//! call the model makes anyway is held, not run, and answered with a short
//! "step limit reached" result. A model that still gives no report gets one
//! written for it from what the run recorded of the calls it made
//! ([`CallMemory::done`]).

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::history;
use model::{Message, Part, Role, ToolChoice};

use super::incomplete::{IncompleteReason, TurnIncomplete};
use super::run_state::RunState;
use super::turn_history::TurnHistory;
use super::{RunEvent, Runner};

/// How many requests the report may take: the one, and one more after a call
/// it made anyway was held (or a retry the loop makes on its own, a thought
/// cut short). A third means the report is not coming.
pub(super) const REPORT_REQUEST_LIMIT: u32 = 2;

/// Why the model is asked for a report, with what the error it replaces says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReportFor {
    /// The turn used `max` steps.
    IterationCap { max: u32 },
    /// `streak` iterations in a row were calls the repeat guard refused.
    RepeatLoop { streak: u32 },
}

impl ReportFor {
    pub(super) fn reason(self) -> IncompleteReason {
        match self {
            Self::IterationCap { .. } => IncompleteReason::IterationCap,
            Self::RepeatLoop { .. } => IncompleteReason::RepeatLoop,
        }
    }

    /// What the turn's notice and journal say it was promised: the step
    /// limit, for the one that has a number.
    pub(super) fn promised(self) -> String {
        match self {
            Self::IterationCap { max } => max.to_string(),
            Self::RepeatLoop { .. } => String::new(),
        }
    }

    /// What the model is told, as the one message of its last request.
    pub(super) fn instruction(self) -> String {
        let why = match self {
            Self::IterationCap { max } => format!("You have used all {max} steps of this turn"),
            Self::RepeatLoop { streak } => {
                format!("Your last {streak} steps were tool calls that were refused as repeats")
            }
        };
        format!(
            "{why}, so tool calls are no longer run. Reply now with a short report: what you \
             found and did so far, what is left to do, and anything that blocked you."
        )
    }
}

/// What a call made after the report was asked for is answered: it did not
/// run. The first words say why the turn is out of calls, so they are true of
/// a turn that ended on the step limit and of one that ended on refused
/// repeats.
fn held_result(why: ReportFor) -> String {
    let cause = match why {
        ReportFor::IterationCap { .. } => "step limit reached",
        ReportFor::RepeatLoop { .. } => "your calls kept being refused as repeats",
    };
    format!(
        "{cause}, report now: this call was not run. Reply with what you found and did so far, \
         and what is left."
    )
}

/// The results of the calls a model made after it was asked for its report:
/// each held, none run.
pub(super) fn held_results(calls: &[String], why: ReportFor) -> Message {
    let parts = calls
        .iter()
        .map(|id| Part::ToolResult {
            call_id: id.clone(),
            content: super::tool_dispatch::error_result(held_result(why)).into(),
        })
        .collect();
    Message::new(Role::User, parts)
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// The turn is out of steps: log it and tell the model, with a message at
    /// the end of the conversation. The history ends on a user message (the
    /// tool results), which the instruction follows as the gathering notice
    /// does.
    pub(super) async fn begin_report(
        &self,
        state: &mut RunState,
        history: &mut TurnHistory,
        why: ReportFor,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) {
        tracing::warn!(
            run_id = %state.run_id,
            reason = why.reason().as_str(),
            iterations = state.iteration,
            max_iterations = self.max_iterations,
            last_tool = %state.last_tool,
            "the turn ran out of steps; asking the model for a report and holding further calls"
        );
        state.reporting = Some(why);
        // The retry a recovering turn forced would ask for a call it may not make.
        state.next_tool_choice = ToolChoice::Auto;
        super::finish::nudge(
            tx,
            history,
            crate::NudgeKind::FinalReport,
            why.instruction(),
        )
        .await;
    }

    /// No report came from the model (the request failed, or it kept calling
    /// tools, or wrote nothing): write one from what the run recorded, show it
    /// as the model's last words and end the turn incomplete.
    pub(super) async fn end_with_summary(
        &self,
        state: &mut RunState,
        history: &mut TurnHistory,
        why: ReportFor,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) {
        tracing::warn!(
            run_id = %state.run_id,
            reason = why.reason().as_str(),
            "no report came from the model; writing one from the calls it made"
        );
        let text = fallback_report(why, &state.memory.done());
        let _ = tx.send(RunEvent::TextDelta(text.clone())).await;
        history.push(Message::assistant_text(text));
        let ending = TurnIncomplete {
            reason: why.reason(),
            promised: why.promised(),
            recovery_spent: state.recovering,
        };
        state.terminal_history_event =
            Some((history::HistoryKind::TurnIncomplete, ending.summary()));
        self.end_incomplete(tx, &state.total_usage, &state.run_id, ending)
            .await;
    }
}

/// The report the run writes when the model gives none: why the turn stopped
/// and the calls it made, newest last, each as it was recorded
/// ([`CallMemory::done`]). It says only what ran and how each ended; what is
/// left is the request, which stays open.
fn fallback_report(why: ReportFor, done: &[String]) -> String {
    let stopped = match why {
        ReportFor::IterationCap { max } => format!("used all {max} steps of this turn"),
        ReportFor::RepeatLoop { .. } => {
            "kept sending tool calls that were refused as repeats".to_string()
        }
    };
    let mut text = format!("The model {stopped} and gave no report, so this is what ran:\n");
    if done.is_empty() {
        text.push_str("- no tool call ran\n");
    }
    for line in done {
        text.push_str("- ");
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(
        "What is left is not known: the request is still open. Send a message to go on from here.",
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instruction_says_why_and_what_to_report() {
        let cap = ReportFor::IterationCap { max: 100 }.instruction();
        assert!(cap.starts_with("You have used all 100 steps of this turn, so tool calls are"));
        assert!(cap.contains("what you found and did so far, what is left to do"));
        let repeat = ReportFor::RepeatLoop { streak: 3 }.instruction();
        assert!(repeat.contains("Your last 3 steps were tool calls that were refused"));
        assert_eq!(ReportFor::IterationCap { max: 7 }.promised(), "7");
        assert_eq!(ReportFor::RepeatLoop { streak: 3 }.promised(), "");
    }

    /// A call made after the report was asked for gets one short answer per
    /// call and runs nothing.
    #[test]
    fn a_held_call_is_answered_not_run() {
        let message = held_results(
            &["a".to_string(), "b".to_string()],
            ReportFor::IterationCap { max: 3 },
        );
        let bodies: Vec<String> = message
            .parts
            .iter()
            .map(|part| match part {
                Part::ToolResult { content, .. } => content.to_string(),
                other => panic!("a result, not {other:?}"),
            })
            .collect();
        assert_eq!(bodies.len(), 2);
        assert!(
            bodies[0].contains("step limit reached, report now"),
            "{}",
            bodies[0]
        );
        assert!(bodies[0].contains("was not run"));
        // The words fit a turn that ran out of refused repeats, not of steps.
        let repeat = held_results(&["a".to_string()], ReportFor::RepeatLoop { streak: 3 });
        let Part::ToolResult { content, .. } = &repeat.parts[0] else {
            panic!("a result");
        };
        let body = content.to_string();
        assert!(!body.contains("step limit"), "{body}");
        assert!(body.contains("refused as repeats"), "{body}");
    }

    /// The summary the run writes lists the calls in the order they ran, and
    /// says so when none did.
    #[test]
    fn the_fallback_report_lists_what_ran() {
        let done = vec![
            "read({\"path\":\"a.rs\"}): ok, FILE a.rs".to_string(),
            "bash({\"command\":\"cargo test\"}): failed, exit=101".to_string(),
        ];
        let text = fallback_report(ReportFor::IterationCap { max: 100 }, &done);
        assert!(text.starts_with("The model used all 100 steps of this turn and gave no report"));
        let first = text.find("- read(").expect("first");
        let second = text.find("- bash(").expect("second");
        assert!(first < second, "{text}");
        assert!(text.ends_with("Send a message to go on from here."));
        let none = fallback_report(ReportFor::RepeatLoop { streak: 3 }, &[]);
        assert!(none.contains("- no tool call ran"), "{none}");
        assert!(none.contains("refused as repeats"));
    }
}
