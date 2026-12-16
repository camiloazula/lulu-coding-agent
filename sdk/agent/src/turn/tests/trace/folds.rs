//! Trace tests of how a fold, a request and a status are named, and of one turn read alone.

use super::*;

/// A fold is named by the verb its calls share, else as calls.
#[test]
fn a_fold_is_named_by_the_verb_its_calls_share() {
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    let ids = ["1", "2", "3", "4", "5", "6"];
    for (at, id) in (1_000..).zip(ids) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    let trace = held.trace(1_200);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    let words = turn.words(fold);
    assert_eq!(
        (words.word.as_str(), words.title.as_str()),
        ("Read", "6 files")
    );

    let mut held = Held::new();
    held.begin(0, "mixed");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    for (at, id) in (1_000..).zip(ids) {
        if id == "6" {
            held.on(at, &start_bash(id));
        } else {
            held.on(at, &start_read(id, &format!("{id}.rs")));
        }
    }
    let trace = held.trace(1_200);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    assert_eq!(turn.words(fold).word, "Calls");
}

/// A request that wrote no text is named by what it did: the calls its reply
/// made.
#[test]
fn a_request_that_wrote_nothing_says_what_it_called() {
    let mut held = Held::new();
    held.begin(0, "look around");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    for (at, id) in [(1_000, "a"), (1_001, "b"), (1_002, "c")] {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    held.on(1_100, &request_start(2));
    held.on(1_200, &request_end(2, 900, 60, 0, 120));
    held.on(1_300, &start_read("d", "d.rs"));
    let trace = held.trace(1_400);
    let turn = &trace.turns[0];
    assert_eq!(turn.words(request(turn, 1)).title, "Called 3 tools");
    assert_eq!(turn.words(request(turn, 2)).title, "Called 1 tool");
    let wrote_nothing = {
        let mut held = Held::new();
        held.begin(0, "go");
        held.on(10, &request_start(1));
        held.on(20, &request_end(1, 900, 0, 0, 10));
        held.trace(30)
    };
    let turn = &wrote_nothing.turns[0];
    assert_eq!(turn.words(request(turn, 1)).title, "No reply");
}

/// One turn read alone is the turn the whole trace holds, so a reader may
/// keep the turns that ended and read again only the one that runs.
#[test]
fn one_turn_read_alone_is_the_same_turn() {
    let mut held = Held::new();
    held.begin(0, "first");
    held.on(10, &request_start(1));
    held.on(300, &text_delta("Done here."));
    held.on(400, &request_end(1, 900, 20, 0, 90));
    held.on(450, &totals(900, 20));
    held.on(500, &idle());
    held.begin(1_000, "second");
    held.on(1_010, &request_start(1));
    held.on(1_100, &start_read("c1", "src/lib.rs"));
    let at = held.at(1_500);
    let whole = held.transcript.trace_at(at);
    assert_eq!(held.transcript.turn_count(), 2);
    for (n, turn) in whole.turns.iter().enumerate() {
        let alone = held.transcript.trace_turn_at(n, at).expect("a turn");
        assert_eq!(format!("{alone:?}"), format!("{turn:?}"), "turn {n}");
    }
    assert!(held.transcript.trace_turn_at(2, at).is_none());
}

/// A status says itself in the words a step says it.
#[test]
fn a_status_says_itself_in_words() {
    assert_eq!(NodeStatus::Waiting.words(), crate::present::WAITING_ON_YOU);
    assert_eq!(NodeStatus::Denied.words(), crate::present::STEP_DENIED);
    assert_eq!(NodeStatus::Running.words(), "running");
    assert_eq!(NodeStatus::Failed.words(), "failed");
}

/// A fold says what went wrong among its calls on its card, so a failure
/// is not hidden in it; one where all went well says nothing more.
#[test]
fn a_fold_counts_its_failed_calls_on_its_card() {
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    let ids = ["1", "2", "3", "4", "5", "6"];
    for (at, id) in (1_000..).zip(ids) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    let clean = held.trace(1_500);
    let fold = only(&clean.turns[0], |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert_eq!(clean.turns[0].words(fold).meta, None, "nothing went wrong");
    for (at, id) in (2_000..).step_by(100).zip(ids) {
        let failed = matches!(id, "2" | "5");
        held.on(
            at,
            &if failed {
                AgentEvent::ToolEnd {
                    call_id: id.to_string(),
                    result: r#"{"code":"error","error":"not found"}"#.to_string(),
                    held: None,
                }
            } else {
                end_ok(id)
            },
        );
    }
    let trace = held.trace(2_700);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    assert_eq!(turn.words(fold).meta.as_deref(), Some("2 failed"));
}

/// A thought cut at the length limit before it had words marks the request
/// its words came in, not the one that ran out, and no thought is a card.
#[test]
fn a_thought_with_words_only_past_a_cut_marks_the_request_they_came_in() {
    let mut held = Held::new();
    held.begin(0, "think it over");
    held.on(10, &request_start(1));
    held.on(100, &thinking("  "));
    held.on(500, &request_end(1, 900, 2_000, 0, 50));
    held.on(510, &request_start(2));
    held.on(600, &thinking("Now it has words."));
    held.on(800, &text_delta("Done thinking."));
    held.on(900, &request_end(2, 950, 10, 0, 50));
    held.on(950, &done());
    held.on(1_000, &idle());

    let trace = held.trace(1_000);
    let turn = &trace.turns[0];
    assert!(
        turn.nodes
            .iter()
            .all(|node| !matches!(node.kind, NodeKind::Thinking) || node.inside.is_some()),
        "no thought is a card: {:#?}",
        turn.nodes
    );
    let (first, second) = (request(turn, 1), request(turn, 2));
    assert_eq!(turn.words(first).thought, None, "it had no words yet");
    assert_eq!(turn.words(second).thought.as_deref(), Some("290ms"));
    let walk = turn.walk();
    assert!(
        walk.iter().all(|stop| !matches!(
            stop.opens,
            crate::turn::trace::Opens::Step(StepRef::Block { .. })
        )),
        "no thought is a stop: {walk:#?}"
    );
    assert_eq!(
        held.transcript.request_thought(0, 2).as_deref(),
        Some("  Now it has words."),
        "the block it carried on, whole"
    );
}
