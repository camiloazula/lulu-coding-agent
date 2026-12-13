//! The last turn: how it ended, a resumed turn, and a recovery chain.

use super::*;

#[test]
fn the_last_turn_is_the_latest_run_that_ended() {
    assert_eq!(last_turn(&[]), None);
    let events = vec![
        event("r1", HistoryKind::UserRequest, "first"),
        event("r1", HistoryKind::TurnCompleted, "turn completed"),
        event("r2", HistoryKind::UserRequest, "what is in the crates?"),
        read_event("r2", "crates/acp/Cargo.toml"),
        event(
            "r2",
            HistoryKind::StallNudged,
            "ends_with_colon: Let me read:",
        ),
        event("r2", HistoryKind::TurnIncomplete, "stalled: Let me read:"),
        // A run that started and never ended (the process died) is not the
        // last turn.
        event("r3", HistoryKind::UserRequest, "lost"),
    ];
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r2"]);
    assert_eq!(last.question.as_deref(), Some("what is in the crates?"));
    assert_eq!(
        last.ending,
        TurnEnding::Incomplete {
            summary: "stalled: Let me read:".into()
        }
    );
    assert_eq!(last.inspected_files, ["crates/acp/Cargo.toml"]);
    assert!(last.is_unfinished());
    assert!(!last.recovery_spent(), "one strike");
}

#[test]
fn every_ending_is_read_and_only_three_are_unfinished() {
    let cases = [
        (HistoryKind::TurnCompleted, TurnEnding::Completed, false),
        (HistoryKind::TurnDeferred, TurnEnding::Deferred, false),
        (
            HistoryKind::TurnErrored,
            TurnEnding::Errored {
                summary: "why".into(),
            },
            true,
        ),
        (HistoryKind::TurnCancelled, TurnEnding::Cancelled, true),
        (
            HistoryKind::TurnIncomplete,
            TurnEnding::Incomplete {
                summary: "why".into(),
            },
            true,
        ),
    ];
    for (kind, ending, unfinished) in cases {
        let events = vec![
            event("r1", HistoryKind::UserRequest, "q"),
            event("r1", kind.clone(), "why"),
        ];
        let last = last_turn(&events).expect("the run ended");
        assert_eq!(last.ending, ending, "{kind:?}");
        assert_eq!(last.is_unfinished(), unfinished, "{kind:?}");
    }
}

#[test]
fn a_resumed_turn_keeps_its_question_and_every_run_that_tried_it() {
    let mut events = vec![
        event("r1", HistoryKind::UserRequest, "what is in the crates?"),
        read_event("r1", "a.rs"),
        event("r1", HistoryKind::TurnIncomplete, "stalled: Let me read:"),
        event("r2", HistoryKind::UserRequest, "go on"),
        recovered("r2", "what is in the crates?", "r1"),
        read_event("r2", "b.rs"),
        read_event("r2", "a.rs"),
        event("r2", HistoryKind::TurnErrored, "server went away"),
    ];
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r1", "r2"]);
    assert_eq!(last.question.as_deref(), Some("what is in the crates?"));
    assert_eq!(last.inspected_files, ["b.rs", "a.rs"]);
    assert!(
        !last.recovery_spent(),
        "an error is not a second stall: the next message resumes again"
    );

    events.push(event("r3", HistoryKind::UserRequest, "again"));
    events.push(recovered("r3", "what is in the crates?", "r2"));
    events.push(event("r3", HistoryKind::TurnIncomplete, "stalled"));
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r1", "r2", "r3"]);
    assert!(last.recovery_spent(), "a resumed run stalled: two strikes");

    // A later question starts over.
    events.push(event("r4", HistoryKind::UserRequest, "something else"));
    events.push(event("r4", HistoryKind::TurnIncomplete, "stalled"));
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r4"]);
    assert!(!last.recovery_spent());
}

#[test]
fn a_recovery_chain_that_loops_back_stops() {
    let events = vec![
        recovered("r1", "q", "r2"),
        recovered("r2", "q", "r1"),
        event("r2", HistoryKind::TurnIncomplete, "stalled"),
    ];
    let last = last_turn(&events).expect("a run ended");
    assert_eq!(last.runs, ["r1", "r2"]);
    assert_eq!(last.question, None, "no run journaled a request");
}

#[test]
fn a_recovered_turn_is_searchable_and_works_on_its_question() {
    let events = vec![
        event("r2", HistoryKind::UserRequest, "go on"),
        recovered("r2", "what is in the crates?", "r1"),
    ];
    let line = serde_json::to_string(&events[1]).unwrap();
    assert!(line.contains(r#""kind":"turn_recovered""#), "{line}");
    assert_eq!(
        task_state_from_events(&events, &layout("s1"))
            .latest_user_request
            .as_deref(),
        Some("what is in the crates?"),
        "the request being worked on is the restated question"
    );
    assert_eq!(
        lookup(&events, LookupQuery::Search("crates".into())),
        "turn recovered (what is in the crates?)"
    );
}
