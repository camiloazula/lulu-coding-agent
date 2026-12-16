//! The grounding rules, each named by what it catches. The numbers of
//! `docs/design/weak-model-guards.md` are a column of that page's table and
//! appear nowhere in the code.

pub(crate) mod missing_file;
pub(crate) mod partial_read;
pub(crate) mod unread_spill;

use capabilities_core::{history::shown_command, CapabilityContext};
use model::StopReason;

use crate::capability::WorkSeen;
use crate::claims::claims_code_change;
use crate::ledger::Observation;

/// The cut-answer rule — the previous generation was cut off; finishing now
/// would accept a half-written answer. Send it back to complete, alone: a cut
/// answer is not one to judge.
pub(crate) fn cut_answer(ctx: &CapabilityContext) -> Option<String> {
    (ctx.run.stop_reason == Some(StopReason::MaxTokens)).then(|| {
        "Your previous answer was cut off at the token limit — it is incomplete. \
         Continue and finish it; do not claim completion until it is done."
            .to_string()
    })
}

/// The undisclosed-tool-failure rule — the last verify-like command this turn
/// did not actually execute (shell-level "command not found"/"not executable",
/// or the dispatch never finished: denied, timed out, could not start, no exit
/// code) — categorically different from a command that ran and reported a real
/// failure. No signal must never be silently treated as a checked signal;
/// bounce unconditionally — independent of any success claim in the prose —
/// until either a verify-like command actually runs, or the retry budget is
/// spent. An answer that says it did not verify makes no claim to check, so it
/// passes.
pub(crate) fn undisclosed_tool_failure(
    verify: Option<&Observation>,
    discloses: bool,
) -> Option<String> {
    let verify = verify.filter(|_| !discloses)?;
    let command = shown_command(verify.target.as_deref().unwrap_or("the verify command"));
    match verify.exit {
        Some(code @ (126 | 127)) => Some(format!(
            "`{command}` did not run (exit {code}: the command was not found or could \
             not start), so it checked nothing. Run a check that exists and say \
             what the result was, or say in your answer that you did not verify it."
        )),
        None => Some(format!(
            "`{command}` did not finish (it was denied, timed out or could not start), \
             so it checked nothing. Run a check that can finish and say what the \
             result was, or say in your answer that you did not verify it."
        )),
        Some(_) => None,
    }
}

/// The fabricated-change rule — worked this turn (without bash) and claims a
/// code change, but nothing was written via the write/edit tools.
pub(crate) fn fabricated_change(work: &WorkSeen, lower: &str) -> Option<String> {
    (work.did_work && !work.wrote && !work.ran_bash && claims_code_change(lower)).then(|| {
        "You described making a code change, but no `write` or `edit` succeeded \
         this turn. Either apply the change with the edit/write tool now, or \
         correct your answer to say it has not been made yet."
            .to_string()
    })
}
