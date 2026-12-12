//! Turn tests of a turn's opening, summary, problem and answer, and of what copy takes.

use super::*;

fn incomplete(promised: &str) -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: crate::TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: promised.to_string(),
            recovery_spent: false,
        },
    }
}

/// `begin` opens a turn with the person's message, and every block that
/// follows is that turn's, up to the next `begin`.
#[test]
fn begin_opens_a_turn_that_holds_what_follows() {
    let mut turn = idle();
    ask(&mut turn, "map the shell card code");
    turn.apply(&text_delta("It lives in tui/shell.rs. More follows."));
    end(&mut turn);
    ask(&mut turn, "why does esc say leave out?");
    turn.apply(&text_delta("Because."));

    let turns = turn.turns();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].message, Some("map the shell card code"));
    assert!(matches!(
        turns[0].blocks.first(),
        Some(Block::UserBar { text, .. }) if text == "map the shell card code"
    ));
    assert!(turns[0].done);
    assert_eq!(turns[1].message, Some("why does esc say leave out?"));
    assert!(!turns[1].done, "the turn running is not done");
    // The second turn's text is still streaming.
    assert!(matches!(turns[1].blocks.last(), Some(Block::Text { .. })));
}

/// A done turn says what it did in one row: the answer's first sentence, its
/// steps, the lines it changed, how long it took.
#[test]
fn a_done_turn_summarises_its_answer_steps_and_changes() {
    let mut turn = idle();
    ask(&mut turn, "rename it");
    for event in edit("src/a.rs", "one\ntwo\nthree\n", "one\n2\nthree\nfour\n") {
        turn.apply(&event);
    }
    for path in ["a.rs", "b.rs", "c.rs"] {
        turn.apply(&AgentEvent::ToolStart {
            name: "read".to_string(),
            label: capabilities_core::tool_label("read", &serde_json::json!({ "path": path })),
            args: serde_json::json!({ "path": path }),
            call_id: path.to_string(),
        });
        turn.apply(&AgentEvent::ToolEnd {
            call_id: path.to_string(),
            result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
            held: None,
        });
    }
    turn.apply(&text_delta(
        "Renamed `one` to `2` in a.rs. Nothing else needed it.\n\nSecond paragraph.",
    ));
    end(&mut turn);

    let [first] = turn.turns().try_into().expect("one turn");
    assert_eq!(first.steps, 4);
    assert_eq!((first.added, first.removed), (2, 1));
    assert_eq!(first.summary, "Renamed `one` to `2` in a.rs.");
    assert!(first.problem.is_none());
    assert!(first.elapsed_ms.is_some());
    let facts = first.work_facts();
    assert_eq!(facts.steps.as_deref(), Some("4 steps"));
    assert_eq!(facts.lines, Some((2, 1)));
    assert!(facts.time.is_some());

    turn.replay_saved("and before?".to_string(), "Nothing.".to_string());
    let saved = &turn.turns()[1];
    assert!(
        saved.work_facts().is_empty(),
        "a saved turn kept no facts and says none"
    );
}

/// A settled edit's lines are read once, not on every call: the answer is
/// the same however often the turns are asked for, and a new conversation
/// forgets them.
#[test]
fn the_lines_an_edit_changed_are_the_same_every_time_they_are_asked() {
    let mut turn = idle();
    ask(&mut turn, "rename it");
    for event in edit("a.rs", "one\n", "2\nthree\n") {
        turn.apply(&event);
    }
    end(&mut turn);
    for _ in 0..3 {
        let [first] = turn.turns().try_into().expect("one turn");
        assert_eq!((first.added, first.removed), (2, 1));
    }
    turn.clear();
    assert!(turn.turns().is_empty());
    ask(&mut turn, "again");
    for event in edit("a.rs", "one\n", "one\n") {
        turn.apply(&event);
    }
    end(&mut turn);
    let [again] = turn.turns().try_into().expect("one turn");
    assert_eq!(
        (again.added, again.removed),
        (0, 0),
        "a new conversation does not read the old call's lines"
    );
}

/// An engine that numbers its calls from the start in each turn must not make
/// the second turn's edit read as the first one's.
#[test]
fn the_same_call_id_in_two_turns_counts_each_turns_own_lines() {
    let mut turn = idle();
    ask(&mut turn, "first");
    for event in edit("a.rs", "one\n", "two\nthree\n") {
        turn.apply(&event);
    }
    end(&mut turn);
    ask(&mut turn, "second");
    for event in edit("b.rs", "x\ny\nz\n", "x\n") {
        turn.apply(&event);
    }
    end(&mut turn);
    let [first, second]: [_; 2] = turn.turns().try_into().expect("two turns");
    assert_eq!((first.added, first.removed), (2, 1));
    assert_eq!((second.added, second.removed), (0, 2));
}

/// Folded reads are counted as the steps they are.
#[test]
fn steps_folded_into_a_block_still_count() {
    let mut turn = idle();
    ask(&mut turn, "read them");
    for path in ["a.rs", "b.rs", "c.rs"] {
        turn.apply(&AgentEvent::ToolStart {
            name: "read".to_string(),
            label: capabilities_core::tool_label("read", &serde_json::json!({ "path": path })),
            args: serde_json::json!({ "path": path }),
            call_id: path.to_string(),
        });
        turn.apply(&AgentEvent::ToolEnd {
            call_id: path.to_string(),
            result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
            held: None,
        });
    }
    // What a consumer that folds takes now.
    let pending = turn.take_pending();
    for block in turn.fold_settle(pending) {
        turn.mark_taken(block);
    }
    let held = turn.held_view();
    assert!(matches!(held.as_slice(), [Block::Steps { .. }]));
    assert_eq!(turn.turns()[0].steps, 3);
}

/// A turn that ended in a problem says the problem's title, and a stop says
/// that you stopped it.
#[test]
fn a_turn_that_ended_in_a_problem_says_its_title() {
    let cases = [
        (
            AgentEvent::Error {
                message: "boom".to_string(),
                source: AgentErrorSource::Run,
            },
            "The turn failed",
        ),
        (
            AgentEvent::Error {
                message: "out".to_string(),
                source: AgentErrorSource::OutOfMemory,
            },
            "The server ran out of memory",
        ),
        (stopped(), "Stopped by you"),
        (
            AgentEvent::TurnIncomplete {
                ending: crate::TurnIncomplete {
                    reason: crate::IncompleteReason::Stalled,
                    promised: String::new(),
                    recovery_spent: false,
                },
            },
            "Stopped before finishing",
        ),
    ];
    for (event, title) in cases {
        let mut turn = idle();
        ask(&mut turn, "go");
        turn.apply(&text_delta("Let me look at it."));
        turn.apply(&event);
        end(&mut turn);
        let [only] = turn.turns().try_into().expect("one turn");
        assert_eq!(only.summary, title);
        assert!(only.problem.is_some(), "{title}");
    }
}

/// The agent going away is a problem of the turn it interrupted.
#[test]
fn the_agent_going_away_is_the_turns_problem() {
    let mut turn = idle();
    ask(&mut turn, "go");
    turn.agent_gone();
    let [only] = turn.turns().try_into().expect("one turn");
    assert_eq!(only.summary, "The agent stopped unexpectedly");
    assert!(only.done);
}

/// A turn nobody asked for (`/retry`, a compaction) is a turn of its own,
/// without a message, and the blocks of a turn do not leak into it.
#[test]
fn a_turn_without_a_message_is_still_a_turn() {
    let mut turn = idle();
    ask(&mut turn, "first");
    turn.apply(&text_delta("One."));
    end(&mut turn);
    turn.begin(None);
    turn.apply(&text_delta("Again."));
    end(&mut turn);
    let turns = turn.turns();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1].message, None);
    assert_eq!(turns[1].summary, "Again.");
    assert_eq!(turns[0].summary, "One.");
}

/// Turns are found again after the oldest taken blocks were dropped past the
/// cap, and after a reflow-style rewrite of the running turn's tail.
#[test]
fn turns_survive_the_cap_and_a_rejection() {
    let mut turn = idle();
    turn.set_taken_cap(4);
    for n in 0..3 {
        ask(&mut turn, &format!("question {n}"));
        turn.apply(&text_delta("Answer."));
        end(&mut turn);
        // The consumer prints everything.
        for block in turn.take_pending() {
            turn.mark_taken(block);
        }
    }
    ask(&mut turn, "last");
    turn.apply(&text_delta("Draft one."));
    turn.apply(&draft_rejected());
    turn.apply(&text_delta("Final."));
    end(&mut turn);
    let turns = turn.turns();
    assert_eq!(turns.len(), 4);
    assert_eq!(turns[3].message, Some("last"));
    assert!(turns[3]
        .blocks
        .iter()
        .any(|block| matches!(block, Block::RejectedDraft { text, .. } if text == "Draft one.")));
    assert_eq!(turns[3].summary, "Final.");
    // One turn read alone is the same turn, past the cap and with blocks
    // taken, waiting and streaming.
    ask(&mut turn, "and one more");
    turn.apply(&text_delta("Stream"));
    let turns = turn.turns();
    for (at, whole) in turns.iter().enumerate() {
        let alone = turn.turn_view(at).expect("a turn");
        assert_eq!(format!("{alone:?}"), format!("{whole:?}"), "turn {at}");
    }
    assert!(turn.turn_view(turns.len()).is_none());
}

/// The first sentence is the first paragraph up to its first full stop that
/// ends a word.
#[test]
fn the_first_sentence_ends_at_a_stop_that_ends_a_word() {
    use crate::turn::first_sentence;
    assert_eq!(first_sentence("Done. More."), "Done.");
    assert_eq!(first_sentence("Use v1.2 here. Then go."), "Use v1.2 here.");
    assert_eq!(
        first_sentence("\n\n  No stop here\nat all"),
        "No stop here at all"
    );
    assert_eq!(first_sentence("Why? Because."), "Why?");
    assert_eq!(first_sentence(""), "");
}

/// A turn's answer is what the model wrote after its last step, not the
/// narration before it; `/copy N` counts back over the turns that have one,
/// `/copy 1` being the reducer's reply.
#[test]
fn a_turns_answer_is_what_follows_its_last_step_and_copy_counts_back() {
    let mut turn = idle();
    turn.replay_saved("first?".to_string(), "One.".to_string());
    ask(&mut turn, "edit it");
    turn.apply(&text_delta("Let me look.\n\n"));
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&text_delta("Done: a is b."));
    end(&mut turn);
    ask(&mut turn, "only a step");
    for event in edit("src/b.rs", "c\n", "d\n") {
        turn.apply(&event);
    }
    end(&mut turn);

    let turns = turn.turns();
    assert_eq!(turns[0].answer(), "One.");
    assert_eq!(turns[1].answer(), "Done: a is b.", "not the narration");
    assert_eq!(turns[2].answer(), "", "a turn of steps alone has none");
    assert_eq!(turn.answer_count(), 2);
    assert_eq!(turn.answer_back(0), None);
    assert_eq!(turn.answer_back(1).as_deref(), Some("Done: a is b."));
    assert_eq!(turn.answer_back(2).as_deref(), Some("One."));
    assert_eq!(turn.answer_back(3), None);
}

/// A turn that stopped short has no answer: what it wrote after its last step
/// was the model saying what it would do. `/copy` and `/copy N` read the same
/// answers, so both pass it over, whether a turn follows it or it is the last.
#[test]
fn an_incomplete_turn_has_no_answer_and_copy_counts_past_it() {
    let mut turn = idle();
    turn.replay_saved("first?".to_string(), "One.".to_string());
    ask(&mut turn, "read the crates");
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&text_delta("Let me read the remaining crates:"));
    turn.apply(&incomplete("Let me read the remaining crates:"));
    end(&mut turn);

    assert_eq!(turn.turns()[1].answer(), "", "the narration is no answer");
    assert_eq!(turn.answer_of(1), None);
    assert_eq!(turn.answer_count(), 1);
    assert_eq!(
        turn.answer_back(1).as_deref(),
        Some("One."),
        "the last answer is the one before the turn that stopped short"
    );
    assert_eq!(turn.answer_back(2), None);

    ask(&mut turn, "and a third");
    turn.apply(&text_delta("Three."));
    end(&mut turn);
    assert_eq!(turn.answer_count(), 2);
    assert_eq!(turn.answer_back(1).as_deref(), Some("Three."));
    assert_eq!(turn.answer_back(2).as_deref(), Some("One."));
    assert_eq!(turn.answer_back(3), None);
}

/// Narration before a step is never the answer, also when the step is the
/// last thing the turn did: the run's reply still holds those words, and
/// `/copy` passes over them as `/copy N` does, to the answer before.
#[test]
fn a_turn_that_ends_on_a_step_leaves_copy_on_the_answer_before() {
    let mut turn = idle();
    turn.replay_saved("first?".to_string(), "One.".to_string());
    ask(&mut turn, "edit it");
    turn.apply(&text_delta("Let me look."));
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    end(&mut turn);
    assert_eq!(turn.reply(), "Let me look.", "the run's reply keeps it");
    assert_eq!(turn.answer_count(), 1);
    assert_eq!(turn.answer_back(1).as_deref(), Some("One."));
    assert_eq!(turn.answer_back(2), None);

    // Mid-turn, past a step and before any new text, likewise.
    ask(&mut turn, "and again");
    turn.apply(&text_delta("Looking again."));
    turn.apply(&start_bash("b1"));
    assert_eq!(turn.answer_back(1).as_deref(), Some("One."));
    // Once an answer streams, it is the last one, as far as it has come.
    turn.apply(&end_ok("b1"));
    turn.apply(&text_delta("Found"));
    assert_eq!(turn.answer_back(1).as_deref(), Some("Found"));
    assert_eq!(turn.answer_back(2).as_deref(), Some("One."));
}

/// `/copy` takes the last answer as the run kept it: a reply continued after
/// a stopped stream, or across a thought, is one text, not its pieces joined
/// as paragraphs.
#[test]
fn copy_takes_a_continued_answer_whole() {
    let mut turn = idle();
    turn.replay_saved("first?".to_string(), "One.".to_string());
    ask(&mut turn, "greet");
    turn.apply(&text_delta("Hello wor"));
    turn.apply(&text_delta("ld draft"));
    turn.apply(&stream_rejected("ld draft"));
    turn.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    turn.apply(&text_delta("ld!"));
    end(&mut turn);
    assert_eq!(turn.answer_back(1).as_deref(), Some("Hello world!"));
    assert_eq!(turn.answer_back(2).as_deref(), Some("One."));
    assert_eq!(turn.answer_count(), 2);

    // A thought in the middle of the answer does not cut it either.
    ask(&mut turn, "the bridge?");
    turn.apply(&text_delta("It hands calls over. "));
    turn.apply(&thinking("what else?"));
    turn.apply(&text_delta("A oneshot returns the reply."));
    end(&mut turn);
    assert_eq!(
        turn.answer_back(1).as_deref(),
        Some("It hands calls over. A oneshot returns the reply.")
    );
}

/// A turn you stopped, or that failed, keeps what it had written after its
/// last step: the start of an answer, which `/copy` takes as it streamed.
/// Narration before the step it stopped in is not one.
#[test]
fn a_stopped_or_failed_turn_keeps_the_answer_it_had_begun() {
    let failed = || AgentEvent::Error {
        source: AgentErrorSource::Run,
        message: "connection reset".to_string(),
    };
    for (name, ending) in [("stopped", stopped()), ("failed", failed())] {
        let mut turn = idle();
        turn.replay_saved("first?".to_string(), "One.".to_string());
        ask(&mut turn, "edit it");
        for event in edit("src/a.rs", "a\n", "b\n") {
            turn.apply(&event);
        }
        turn.apply(&text_delta("Half an ans"));
        turn.apply(&ending);
        assert_eq!(turn.turns()[1].answer(), "Half an ans", "{name}");
        assert_eq!(
            turn.answer_back(1).as_deref(),
            Some("Half an ans"),
            "{name}"
        );
        assert_eq!(turn.answer_back(2).as_deref(), Some("One."), "{name}");

        ask(&mut turn, "edit it again");
        turn.apply(&text_delta("Let me look."));
        turn.apply(&start_bash("b1"));
        turn.apply(&ending);
        assert_eq!(turn.turns()[2].answer(), "", "{name}: narration");
        assert_eq!(
            turn.answer_back(1).as_deref(),
            Some("Half an ans"),
            "{name}"
        );
        assert_eq!(turn.answer_count(), 2, "{name}");
    }
}
