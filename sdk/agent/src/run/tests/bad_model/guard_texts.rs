//! The run loop's guards tell the model what is true and classify what it
//! did the way it did it. Measured on a local model over 35 trials: a `cat >
//! f << 'EOF'` was counted as a read (told "this command only reads files",
//! no reset of the repeat guard, so a rewritten program run again was
//! refused), a refusal said "made 2 times" of a call that ran once and gave
//! nothing back, a write of the same bytes again counted as a change, a
//! placeholder invited a re-run the repeat guard refused, a stall could be
//! nudged once a run, and lists of tools named tools the request did not
//! offer. Each test below plays the habit through the real run loop and the
//! real io tools.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

mod refused_streak;
mod repeats;
mod shed_reruns;
mod stalls;
mod texts;

/// The tool result answering `call_id` in `messages`.
fn result_of(messages: &[Message], call_id: &str) -> String {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .find_map(|part| match part {
            Part::ToolResult {
                call_id: id,
                content,
            } if id == call_id => Some(content.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for {call_id}"))
}

fn bash_args(command: &str) -> String {
    serde_json::json!({ "command": command }).to_string()
}

fn write_args(path: &str, content: &str) -> String {
    serde_json::json!({ "path": path, "content": content }).to_string()
}

/// The requests a turn that ends by the refused streak makes after it: the one
/// that asks for the model's report, and the one after the call it made anyway
/// was held (`final_report`).
const REPORT_REQUEST: usize = 2;

/// The most requests a model that re-runs a call every time it sees a stub may
/// cost: its first call, the free re-run, the three refused repeats the streak
/// allows, and the requests for its report.
const REREAD_REQUESTS: usize = 2 + REFUSED_CALL_STREAK_LIMIT as usize + REPORT_REQUEST;

/// The run ended by the refused-call streak, and not by the iteration cap: it
/// is incomplete, with the report written for the model that gave none.
fn ended_by_the_refused_streak(events: &[RunEvent<String>]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            RunEvent::TurnIncomplete(ending) if ending.reason == IncompleteReason::RepeatLoop
        )
    }) && !events.iter().any(|event| {
        matches!(
            event,
            RunEvent::TurnIncomplete(ending) if ending.reason == IncompleteReason::IterationCap
        )
    })
}
