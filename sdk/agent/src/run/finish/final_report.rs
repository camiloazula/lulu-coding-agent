//! The turn's last request when it runs out: the iteration limit, or a model that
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
//! ([`SeenCalls::done`]).

use std::ops::ControlFlow;

use model::{Message, Part, Role, ToolChoice};

use super::log_incomplete;
use crate::run::close::{Ending, LoopNext};
use crate::run::open::open_run::OpenRun;
use crate::run::reply::incomplete::{IncompleteReason, TurnIncomplete};
use crate::run::reply::Reply;
use crate::run::request::build_assistant_message;
use crate::run::run_history::backfill_placeholder;
use crate::run::stream::cut_reply::{split_whole_calls, CutKind};
use crate::run::stream::StreamedCall;
use crate::run::{Deps, RunEvent};

/// How many requests the report may take: the one, and one more after a call
/// it made anyway was held (or a retry the loop makes on its own, a thought
/// cut short). A third means the report is not coming.
pub(super) const REPORT_REQUEST_LIMIT: u32 = 2;

/// Why the model is asked for a report, with what the error it replaces says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::run) enum ReportFor {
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
/// a turn that ended on the iteration limit and of one that ended on refused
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
pub(super) fn held_results(calls: &[StreamedCall], why: ReportFor) -> Message {
    let parts = calls
        .iter()
        .map(|call| Part::ToolResult {
            call_id: call.id.clone(),
            content: crate::run::tools::tool_dispatch::error_result(held_result(why)).into(),
        })
        .collect();
    Message::new(Role::User, parts)
}

/// Count the iteration and hold the turn to its limits. Hard ceiling: a
/// model that keeps calling a failing tool would otherwise loop forever. The
/// turn does not just end in an error with what it found thrown away: the
/// model is asked, once, for a report, and any call it still makes is held.
/// A report out of requests ends the run on the summary the run writes.
pub(in crate::run) async fn check_iteration_budget<D: Deps>(
    run: &mut OpenRun<'_, D>,
) -> ControlFlow<LoopNext> {
    let runner = run.runner;
    let iteration_n = run.state.begin_iteration();
    if run.state.report.reporting.is_none() && iteration_n > runner.max_iterations {
        begin_report(
            run,
            ReportFor::IterationCap {
                max: runner.max_iterations,
            },
        )
        .await;
    }
    if let Some(why) = run.state.report.reporting {
        if run.state.report.requests >= REPORT_REQUEST_LIMIT {
            return ControlFlow::Break(LoopNext::End(end_with_summary(run, why).await));
        }
        run.state.report.requests += 1;
    }
    ControlFlow::Continue(())
}

/// The turn is out of steps: log it and tell the model, with a message at
/// the end of the conversation. The history ends on a user message (the
/// tool results), which the instruction follows as the gathering notice
/// does.
pub(in crate::run) async fn begin_report<D: Deps>(run: &mut OpenRun<'_, D>, why: ReportFor) {
    let state = &mut run.state;
    tracing::warn!(
        run_id = %state.run_id,
        reason = why.reason().as_str(),
        iterations = state.iteration,
        max_iterations = run.runner.max_iterations,
        last_tool = %state.last_tool,
        "the turn ran out of steps; asking the model for a report and holding further calls"
    );
    state.report.reporting = Some(why);
    // The retry a recovering turn forced would ask for a call it may not make.
    state.request.tool_choice = ToolChoice::Auto;
    super::nudge(run, crate::NudgeKind::FinalReport, why.instruction()).await;
}

/// No report came from the model (the request failed, or it kept calling
/// tools, or wrote nothing): write one from what the run recorded, show it
/// as the model's last words and end the turn incomplete.
pub(super) async fn end_with_summary<D: Deps>(run: &mut OpenRun<'_, D>, why: ReportFor) -> Ending {
    tracing::warn!(
        run_id = %run.state.run_id,
        reason = why.reason().as_str(),
        "no report came from the model; writing one from the calls it made"
    );
    let text = fallback_report(why, &run.state.seen_calls.done());
    run.events.send(RunEvent::TextDelta(text.clone())).await;
    run.history.push(Message::assistant_text(text));
    let ending = TurnIncomplete {
        reason: why.reason(),
        promised: why.promised(),
        recovery_spent: run.state.recovering,
    };
    Ending::Incomplete(log_incomplete(run, ending))
}

/// The report the run writes when the model gives none: why the turn stopped
/// and the calls it made, newest last, each as it was recorded
/// ([`SeenCalls::done`]). It says only what ran and how each ended; what is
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

/// The report the turn is asked for when it is out of steps: its text is
/// the turn's last message and the turn ends incomplete. A call the model
/// makes anyway is held and answered, and it is asked once more; a request
/// that failed, or a reply that still has no text, ends the turn on the
/// summary the run writes itself.
pub(in crate::run) async fn take_report<D: Deps>(
    run: &mut OpenRun<'_, D>,
    why: ReportFor,
    mut reply: Reply,
) -> LoopNext {
    // How the reply was cut while a call was being written, if it
    // was (see `cut_reply`). It is read first so the report
    // never takes a half-written call, or the text of a silenced
    // stream, for what the model meant.
    let cut_kind = reply.cut_kind();
    // A cut reply keeps the calls that arrived whole (held, like
    // any call after the report was asked for); the call it was
    // writing is gone, not sent back with arguments it never
    // finished. What it wrote of a report is not the report: a
    // reply cut short has no end (the run writes the summary).
    let cut_reply = reply.result.is_ok() && cut_kind.is_some();
    if let (true, Some(kind)) = (cut_reply, &cut_kind) {
        let looped = match kind {
            CutKind::Looped { id } => Some(id.as_str()),
            _ => None,
        };
        let (whole, lost) = split_whole_calls(run, &reply.calls, looped);
        tracing::warn!(
            run_id = %run.state.run_id,
            step = run.state.iteration,
            kept = whole.len(),
            dropped = %lost.join(", "),
            cut = ?kind,
            "the report was cut while a tool call was being written"
        );
        reply.calls.retain(|call| whole.contains(&call.id));
    }
    if reply.result.is_ok() && !cut_reply && reply.calls.is_empty() && !reply.text.trim().is_empty()
    {
        run.history
            .push(build_assistant_message(reply.thinking, reply.text, &[]));
        let ending = TurnIncomplete {
            reason: why.reason(),
            promised: why.promised(),
            recovery_spent: run.state.recovering,
        };
        return LoopNext::End(Ending::Incomplete(log_incomplete(run, ending)));
    }
    if reply.result.is_ok() && !reply.calls.is_empty() {
        run.history.push(build_assistant_message(
            reply.thinking,
            reply.text,
            &reply.calls,
        ));
        run.history.push(held_results(&reply.calls, why));
        if run.state.report.requests < REPORT_REQUEST_LIMIT {
            return LoopNext::Again;
        }
    } else if reply.result.is_ok() {
        run.history
            .push(build_assistant_message(reply.thinking, reply.text, &[]));
        backfill_placeholder(&mut run.history);
    }
    LoopNext::End(end_with_summary(run, why).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instruction_says_why_and_what_to_report() {
        let instruction = ReportFor::IterationCap { max: 100 }.instruction();
        assert!(
            instruction.starts_with("You have used all 100 steps of this turn, so tool calls are")
        );
        assert!(instruction.contains("what you found and did so far, what is left to do"));
        let repeat = ReportFor::RepeatLoop { streak: 3 }.instruction();
        assert!(repeat.contains("Your last 3 steps were tool calls that were refused"));
        assert_eq!(ReportFor::IterationCap { max: 7 }.promised(), "7");
        assert_eq!(ReportFor::RepeatLoop { streak: 3 }.promised(), "");
    }

    /// A call made after the report was asked for gets one short answer per
    /// call and runs nothing.
    #[test]
    fn a_held_call_is_answered_not_run() {
        let call = |id: &str| StreamedCall::whole(id.into(), "read".into(), "{}".into());
        let message = held_results(&[call("a"), call("b")], ReportFor::IterationCap { max: 3 });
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
        let repeat = held_results(&[call("a")], ReportFor::RepeatLoop { streak: 3 });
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
