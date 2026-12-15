//! Tests of a problem's title, commands, cause and buttons.

use super::{TurnProblem, Way};

/// The problem titles and their commands (§9.10), pinned: every frontend
/// says these words.
#[test]
fn each_problem_has_its_title_and_commands() {
    let shown: Vec<(&str, Vec<String>)> = TurnProblem::ALL
        .iter()
        .map(|problem| {
            let hints = problem
                .hints()
                .iter()
                .map(|hint| format!("{} {}", hint.command, hint.words))
                .collect();
            (problem.title(), hints)
        })
        .collect();
    let hints = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        shown,
        [
            (
                "Stopped before finishing",
                hints(&["/retry start over", "/model try another model"])
            ),
            (
                "Stopped again before finishing",
                hints(&["/retry start over", "/model try another model"])
            ),
            ("The turn failed", hints(&["/model change provider"])),
            (
                "The server ran out of memory",
                hints(&[
                    "/compact shrink the conversation",
                    "/model cap the context window"
                ])
            ),
            (
                "Lulu could not run the turn",
                hints(&["/model change provider"])
            ),
            ("The agent stopped unexpectedly", hints(&["/exit quit"])),
        ]
    );
}

/// An incomplete turn's problem is its strike, with the title its notice
/// starts with.
#[test]
fn an_incomplete_turn_is_its_strike() {
    for recovery_spent in [false, true] {
        let ending = crate::TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: String::new(),
            recovery_spent,
        };
        let problem = TurnProblem::incomplete(&ending);
        assert_eq!(
            problem,
            TurnProblem::Incomplete {
                again: recovery_spent
            }
        );
        assert_eq!(problem.title(), ending.title());
        assert!(ending.notice().starts_with(problem.title()));
    }
}

/// A problem as plain text (§9.10): glyph and title, the cause as a
/// sentence, the way forward in commands; no resume on a second strike.
#[test]
fn a_problem_reads_as_glyph_title_cause_and_the_way_forward() {
    assert_eq!(
        TurnProblem::Incomplete { again: false }
            .text("it said \"Let me read:\" but made no tool call", true),
        "▲ Stopped before finishing\nIt said \"Let me read:\" but made no tool call.\n\
         send a message to resume · /retry start over · /model try another model"
    );
    assert_eq!(
        TurnProblem::Incomplete { again: true }.text("the reply was cut off", true),
        "▲ Stopped again before finishing\nThe reply was cut off.\n\
         /retry start over · /model try another model"
    );
    assert_eq!(
        TurnProblem::Failed.text("model   unreachable", true),
        "✗ The turn failed\nModel unreachable.\n/retry try again · /model change provider"
    );
    assert_eq!(
        TurnProblem::NotRun.text("no conversation", true),
        "✗ Lulu could not run the turn\nNo conversation.\n/model change provider"
    );
    assert_eq!(
        TurnProblem::AgentGone.text("Restart it.", false),
        "✗ The agent stopped unexpectedly\nRestart it."
    );
    assert_eq!(TurnProblem::Failed.text("", false), "✗ The turn failed");
}

#[test]
fn a_sentence_starts_upper_case_and_ends_with_a_stop() {
    assert_eq!(super::sentence("  it  broke "), "It broke.");
    assert_eq!(super::sentence("Done!"), "Done!");
    assert_eq!(super::sentence(" "), "");
}

/// Each error source is its problem; a cancel is a stop, not a problem.
#[test]
fn each_error_source_is_its_problem() {
    use crate::AgentErrorSource;
    assert_eq!(
        TurnProblem::of_error(AgentErrorSource::Run),
        Some(TurnProblem::Failed)
    );
    assert_eq!(
        TurnProblem::of_error(AgentErrorSource::OutOfMemory),
        Some(TurnProblem::OutOfMemory)
    );
    assert_eq!(
        TurnProblem::of_error(AgentErrorSource::Agent),
        Some(TurnProblem::NotRun)
    );
    assert_eq!(TurnProblem::of_error(AgentErrorSource::Cancel), None);
}

/// A button for every way the TUI offers: the redo where there is one, then
/// one for each command that is an action. The first is the one to press, so
/// it is the redo's whenever the problem has one, and the words cannot drift
/// from `redo()` and `hints()`.
#[test]
fn every_way_the_tui_offers_is_a_button() {
    for problem in TurnProblem::ALL {
        let ways = problem.ways();
        let redo = ways
            .first()
            .filter(|way| matches!(way, Way::Resume | Way::TryAgain));
        assert_eq!(redo.is_some(), problem.redo().is_some(), "{problem:?}");
        let commands: Vec<&str> = ways.iter().filter_map(|way| way.command()).collect();
        let offered: Vec<&str> = problem
            .hints()
            .iter()
            .map(|hint| hint.command)
            .filter(|command| *command != "/exit")
            .collect();
        let mut wanted = commands.clone();
        // `/retry` as the redo of a failed run is not one of the hints.
        if matches!(redo, Some(Way::TryAgain)) {
            wanted.remove(0);
        }
        assert_eq!(wanted, offered, "{problem:?}");
    }
    assert_eq!(
        TurnProblem::OutOfMemory
            .ways()
            .iter()
            .map(|way| way.label())
            .collect::<Vec<_>>(),
        [
            "Try again",
            "Compact the conversation",
            "Cap the context window…"
        ]
    );
    assert_eq!(
        TurnProblem::Incomplete { again: false }
            .ways()
            .iter()
            .map(|way| way.label())
            .collect::<Vec<_>>(),
        ["Resume", "Start over", "Try another model…"]
    );
    assert!(TurnProblem::AgentGone.ways().is_empty(), "nothing to press");
}
