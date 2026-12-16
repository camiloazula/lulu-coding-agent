//! The assistant half of the durable pair a turn that did not finish leaves
//! behind: the markers of a cancelled, a failed and an incomplete turn.

use capabilities_core::history::RunDigest;

use crate::present::text::trim_blank_lines;
use crate::run::TurnIncomplete;

/// The assistant half of the durable pair a cancelled turn leaves behind, so a
/// resumed conversation continues coherently without pretending a partial
/// answer completed. After the fixed sentence it says what the run did
/// before the stop (the journal's finished calls, see [`what_it_did`]) and,
/// when the stop ended the run's background job, which one.
pub(super) fn cancelled_turn_marker(digest: &RunDigest, stopped_job: Option<&str>) -> String {
    let job = stopped_job.map_or_else(String::new, |command| {
        format!("\n{}", stopped_job_sentence(command))
    });
    format!(
        "<turn_cancelled>\n\
         The previous assistant turn was cancelled by the user before completion. The user's request is preserved above for continuity, but no assistant answer was completed or saved. Any tool calls or shell commands from that interrupted turn may have partially executed.{job}{}\n\
         </turn_cancelled>",
        what_it_did(digest, "What it did before the stop:")
    )
}

/// The assistant half of the durable pair a failed turn leaves behind.
pub(super) fn errored_turn_marker(digest: &RunDigest) -> String {
    format!(
        "<turn_errored>\n\
         The previous assistant turn failed with an error before completion. The user's request is preserved above, but no assistant answer was completed or saved. Any tool calls from that turn did run.{}\n\
         </turn_errored>",
        what_it_did(digest, "What it did before it failed:")
    )
}

/// The sentence for a background job a stop ended: said in the saved marker
/// and in the note a resumed turn starts with.
pub(crate) fn stopped_job_sentence(command: &str) -> String {
    let command: String = command.split_whitespace().collect::<Vec<_>>().join(" ");
    // The journal's line is cut already; a command that came from the board
    // (a stop that landed late) is cut here, the same way.
    let command = crate::run::truncate_job_command(&command);
    format!(
        "It had started a background job, `{}`; the stop killed it; do not wait for it.",
        capabilities_core::defang(&command)
    )
}

/// What the run did before it stopped, as a line break and the lines of
/// `digest` under `heading`; or, when the run made no call that finished,
/// the sentence that says so. Nothing when the journal held nothing of the
/// run (no journal: it is not known what ran).
fn what_it_did(digest: &RunDigest, heading: &str) -> String {
    if !digest.recorded {
        return String::new();
    }
    if digest.lines.is_empty() {
        return "\nIt made no tool call that finished.".to_string();
    }
    format!("\n{heading}\n{}", digest.list())
}

/// The assistant half of the durable pair an incomplete turn leaves behind:
/// the turn is marked unfinished, and the model's narration (which a small
/// model tends to copy on the next turn) is not kept as its answer.
pub(super) fn incomplete_turn_marker(incomplete: &TurnIncomplete) -> String {
    format!(
        "<turn_incomplete reason=\"{}\">\nThe previous assistant turn stopped before finishing: \
         {}. No final answer was given; the user's request above is still open, and any tool \
         calls from that turn did run.\n</turn_incomplete>",
        incomplete.reason.as_str(),
        incomplete.detail(),
    )
}

/// The assistant half of the durable pair a turn leaves behind when it ended
/// incomplete with a report (the iteration limit, a loop of refused calls): the
/// report, as the model wrote it, then the marker that says the request is
/// still open.
pub(super) fn incomplete_turn_with_report(report: &str, incomplete: &TurnIncomplete) -> String {
    let report = trim_blank_lines(report);
    if report.is_empty() {
        return incomplete_turn_marker(incomplete);
    }
    // The marker after a report does not say no answer was given: the report
    // is above it. And calls the model made after it was asked for the report
    // were held, so "every call did run" would be false of this turn.
    format!(
        "{report}\n\n<turn_incomplete reason=\"{}\">\nThe previous assistant turn stopped before \
         finishing: {}. The report above is what it found and did; the user's request above is \
         still open. The calls it made before the stop ran; a call it made after it was asked \
         for the report was held and did not run.\n</turn_incomplete>",
        incomplete.reason.as_str(),
        incomplete.detail(),
    )
}
