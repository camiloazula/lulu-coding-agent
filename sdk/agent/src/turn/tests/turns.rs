//! The transcript as turns (design spec §9.4).

use std::time::Instant;

use super::support::*;
use crate::turn::{Block, UserMessage};
use crate::{AgentErrorSource, AgentEvent};

fn said(text: &str) -> UserMessage {
    UserMessage {
        text: text.to_string(),
        verb_len: None,
    }
}

fn ask(turn: &mut Turn, text: &str) {
    turn.begin_at(Some(said(text)), Instant::now());
}

fn edit(path: &str, before: &str, after: &str) -> [AgentEvent; 2] {
    let args = serde_json::json!({ "path": path });
    [
        AgentEvent::ToolStart {
            name: "edit".to_string(),
            label: capabilities_core::tool_label("edit", &args),
            args,
            call_id: "e1".to_string(),
        },
        AgentEvent::ToolEnd {
            call_id: "e1".to_string(),
            result: serde_json::json!({
                "code": "ok",
                "data": { "path": path, "before": before, "after": after },
            })
            .to_string(),
            held: None,
        },
    ]
}

fn incomplete(promised: &str) -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: crate::TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: promised.to_string(),
            recovery_spent: false,
        },
    }
}

fn end(turn: &mut Turn) {
    turn.apply(&done());
    turn.apply(&AgentEvent::TurnIdle);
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

/// A turn splits at its last step: the thoughts, steps and narration before
/// it are the work, what follows is the answer, the problem and the footer.
#[test]
fn a_turn_splits_into_its_work_and_what_follows_its_last_step() {
    let mut turn = idle();
    ask(&mut turn, "edit it");
    turn.apply(&AgentEvent::ThinkingDelta {
        data: "hm".to_string(),
    });
    turn.apply(&text_delta("Let me look.\n\n"));
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&text_delta("Done: a is b."));
    end(&mut turn);

    let turns = turn.turns();
    let view = &turns[0];
    let work = view.work();
    assert!(
        matches!(
            work,
            [
                Block::Thinking { .. },
                Block::Text { text },
                Block::ToolCall { .. }
            ] if text.starts_with("Let me look")
        ),
        "{work:?}"
    );
    let after = view.after_work();
    assert!(
        matches!(after.first(), Some(Block::Text { text }) if text == "Done: a is b."),
        "the answer is first after the work: {after:?}"
    );
    assert!(
        matches!(after.last(), Some(Block::Stats { .. })),
        "and the footer last: {after:?}"
    );
    assert_eq!(
        1 + work.len() + after.len(),
        view.blocks.len(),
        "the message, the work and the rest are the whole turn"
    );
    assert_eq!(
        crate::turn::work_end(&view.blocks[..view.body]),
        1 + work.len(),
        "the same place a frontend finds in the blocks it holds"
    );
}

/// A turn that ran no step has no work: its thoughts and text are what it
/// says. One that ended in a problem keeps the problem out of the work.
#[test]
fn a_turn_with_no_step_has_no_work_and_a_problem_is_never_work() {
    let mut turn = idle();
    ask(&mut turn, "what is the session id");
    turn.apply(&AgentEvent::ThinkingDelta {
        data: "hm".to_string(),
    });
    turn.apply(&text_delta("It is a1."));
    end(&mut turn);
    ask(&mut turn, "again");
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&AgentEvent::Error {
        message: "connection refused".to_string(),
        source: AgentErrorSource::Run,
    });
    turn.apply(&AgentEvent::TurnIdle);

    let turns = turn.turns();
    assert!(turns[0].work().is_empty());
    assert_eq!(turns[0].after_work().len(), turns[0].blocks.len() - 1);
    let failed = &turns[1];
    assert_eq!(failed.work().len(), 1, "the step");
    assert!(
        failed
            .after_work()
            .iter()
            .any(|block| matches!(block, Block::Failed { .. })),
        "the problem stands in the answer's place"
    );
    assert!(failed.problem.is_some());
    // No blocks, or a turn nobody asked for: nothing to split.
    assert_eq!(crate::turn::work_end(&[]), 0);
    assert_eq!(crate::turn::work_start(&[]), 0);
}

/// The work is everything between your message and the answer: a thought the
/// model had after its last step is work too, not a row of its own between
/// the folded steps and the answer.
#[test]
fn a_thought_after_the_last_step_is_work() {
    let mut turn = idle();
    ask(&mut turn, "edit it");
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&AgentEvent::ThinkingDelta {
        data: "that is done".to_string(),
    });
    turn.apply(&text_delta("Done: a is b."));
    end(&mut turn);

    let turns = turn.turns();
    let view = &turns[0];
    assert!(
        matches!(
            view.work(),
            [Block::ToolCall { .. }, Block::Thinking { .. }]
        ),
        "{:?}",
        view.work()
    );
    assert!(
        matches!(view.after_work().first(), Some(Block::Text { text }) if text == "Done: a is b."),
        "the answer follows the thought: {:?}",
        view.after_work()
    );
    assert!(matches!(
        view.after_work().last(),
        Some(Block::Stats { .. })
    ));
    assert_eq!(view.answer(), "Done: a is b.");
    assert_eq!(view.steps, 1, "a thought is no step");
}

/// The work stops at the first text with something in it: a thought, blank
/// text and a rejected draft before it are work, and what follows it is not,
/// whether or not the turn has a footer.
#[test]
fn the_work_runs_up_to_the_answer_and_no_further() {
    let draft = |text: &str| Block::RejectedDraft {
        text: text.to_string(),
        capability: "check".to_string(),
        reason: "too short".to_string(),
        continues: false,
    };
    let thought = || Block::Thinking {
        text: "hm".to_string(),
        elapsed_ms: Some(1),
    };
    let call = || Block::ToolCall {
        call_id: "c1".to_string(),
        name: "edit".to_string(),
        label: crate::shell::local_run_label("x"),
        args: serde_json::json!({}),
        status: crate::turn::ToolStatus::Done,
        result: None,
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(1),
    };
    let you = Block::UserBar {
        text: "go".to_string(),
        verb_len: None,
    };
    let text = |text: &str| Block::Text {
        text: text.to_string(),
    };
    let (call, thought_a, thought_b) = (call(), thought(), thought());
    let (draft, blank, answer, late) = (draft("short"), text("  \n"), text("Done."), text("Late."));
    let work_of = |blocks: &[&Block]| crate::turn::work_end(blocks);

    // A thought, blank text, a rejected draft, then the answer, then nothing.
    let blocks = [&you, &call, &thought_a, &blank, &draft, &answer];
    assert_eq!(work_of(&blocks), 5);
    // A thought after the answer is the answer's, not work.
    let blocks = [&you, &call, &answer, &thought_b];
    assert_eq!(work_of(&blocks), 2);
    // A second answer text ends the work at the first.
    let blocks = [&you, &call, &thought_a, &answer, &late];
    assert_eq!(work_of(&blocks), 3);
    // A turn that is still thinking after its last step: the thought is work.
    let blocks = [&you, &call, &thought_a];
    assert_eq!(work_of(&blocks), 3);
}

/// A turn that ran no step has no work, however it begins: a lone thought
/// before the answer is what the turn says, so it makes no work row.
#[test]
fn a_turn_of_only_a_thought_has_no_work() {
    let mut turn = idle();
    ask(&mut turn, "what is the session id");
    turn.apply(&AgentEvent::ThinkingDelta {
        data: "hm".to_string(),
    });
    end(&mut turn);

    let turns = turn.turns();
    let view = &turns[0];
    assert!(
        view.blocks
            .iter()
            .any(|block| matches!(block, Block::Thinking { .. })),
        "{:?}",
        view.blocks
    );
    assert!(view.work().is_empty());
    assert_eq!(view.after_work().len(), view.blocks.len() - 1);
    assert_eq!(
        crate::turn::work_end(&view.blocks[..view.body]),
        crate::turn::work_start(&view.blocks)
    );
}

/// Your `!cmd` run between turns is printed into the turn before it, after
/// its footer: it is kept with the turn but is not its work, so the answer
/// and the footer stay out of the work.
#[test]
fn a_command_printed_after_a_turn_is_not_its_work() {
    let mut turn = idle();
    ask(&mut turn, "edit it");
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&text_delta("Done: a is b."));
    end(&mut turn);
    turn.push(Block::ToolCall {
        call_id: "local-command-1".to_string(),
        name: crate::turn::LOCAL_RUN.to_string(),
        label: crate::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: crate::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(30),
    });

    let turns = turn.turns();
    let view = &turns[0];
    assert!(
        matches!(view.work(), [Block::ToolCall { name, .. }] if name == "edit"),
        "the edit alone: {:?}",
        view.work()
    );
    assert!(
        matches!(view.after_work().first(), Some(Block::Text { text }) if text == "Done: a is b."),
        "the answer follows the work: {:?}",
        view.after_work()
    );
    assert!(
        matches!(view.after_work().last(), Some(Block::ToolCall { name, .. }) if name == crate::turn::LOCAL_RUN),
        "and the run stays with the turn, after its footer"
    );
    assert_eq!(view.answer(), "Done: a is b.");
    assert_eq!(
        (view.steps, view.added, view.removed),
        (1, 1, 1),
        "the work's facts are the edit's: the run is not a step the turn took"
    );
    assert_eq!(view.body, view.blocks.len() - 1, "the run is past its end");
}

/// A turn that ended with no footer (nothing was counted: no tokens, no
/// time) is still over where it ended: the `!cmd` printed after it is not its
/// work, though no `Stats` block stands before it to say where the turn ended.
#[test]
fn a_command_after_a_turn_with_no_footer_is_not_its_work() {
    let mut turn = idle();
    ask(&mut turn, "edit it");
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&text_delta("Done."));
    turn.apply(&AgentEvent::Done {
        input_tokens: 0,
        output_tokens: 0,
    });
    turn.apply(&AgentEvent::TurnIdle);
    turn.push(Block::ToolCall {
        call_id: "local-command-1".to_string(),
        name: crate::turn::LOCAL_RUN.to_string(),
        label: crate::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: crate::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(30),
    });

    let turns = turn.turns();
    let view = &turns[0];
    assert!(
        !view
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Stats { .. })),
        "no footer: {:?}",
        view.blocks
    );
    assert!(
        matches!(view.work(), [Block::ToolCall { name, .. }] if name == "edit"),
        "the edit alone: {:?}",
        view.work()
    );
    assert_eq!(view.steps, 1);
    assert_eq!(view.body, view.blocks.len() - 1);
    assert_eq!(view.answer(), "Done.");
}

/// A turn that runs has no end yet: every block it holds is its own.
#[test]
fn every_block_of_a_turn_that_runs_is_its_own() {
    let mut turn = idle();
    ask(&mut turn, "edit it");
    for event in edit("src/a.rs", "a\n", "b\n") {
        turn.apply(&event);
    }
    turn.apply(&text_delta("Done."));
    let turns = turn.turns();
    assert!(!turns[0].done);
    assert_eq!(turns[0].body, turns[0].blocks.len());
    assert_eq!(turns[0].steps, 1);
}

/// A turn replayed from a saved session holds your message and its answer and
/// says it is only that: no steps, no lines, no time to count. It holds no
/// notice of its own: what a session keeps is said once, by the frontend that
/// opens it. A turn run now is not marked, and a new conversation forgets the
/// mark with the turns.
#[test]
fn a_replayed_turn_is_marked_as_the_saved_words_only() {
    let mut turn = idle();
    turn.replay_saved(
        "what does the bridge do?".to_string(),
        "It hands calls to the runtime. More.".to_string(),
    );
    turn.replay_saved("and events?".to_string(), String::new());
    ask(&mut turn, "now?");
    end(&mut turn);

    let turns = turn.turns();
    assert_eq!(turns.len(), 3);
    assert!(turns[0].saved && turns[1].saved && !turns[2].saved);
    assert!(turns[0].done && turns[1].done);
    assert_eq!(turns[0].message, Some("what does the bridge do?"));
    assert_eq!(turns[0].summary, "It hands calls to the runtime.");
    assert_eq!(
        (turns[0].steps, turns[0].added, turns[0].removed),
        (0, 0, 0)
    );
    assert!(!turns[0]
        .blocks
        .iter()
        .any(|block| matches!(block, Block::System { .. })));
    // No answer was saved: the turn holds the message alone.
    assert!(!turns[1]
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Text { .. })));
    turn.clear();
    assert!(turn.turns().is_empty());
}

/// A done turn's work folds from three rows; a running turn never does, and
/// the last turn does not while it ended in a problem, so what went wrong
/// stays in view. Once another turn follows it, it folds like any other.
#[test]
fn a_done_turns_work_folds_from_three_rows_and_not_while_its_problem_is_last() {
    use crate::turn::{folds_work, WORK_FOLDS_AT};
    assert_eq!(WORK_FOLDS_AT, 3);
    assert!(folds_work(true, false, true, 3));
    assert!(folds_work(true, false, false, 12));
    assert!(
        !folds_work(true, false, true, 2),
        "two rows stay as they are"
    );
    assert!(!folds_work(false, false, true, 5), "a running turn is open");
    assert!(
        !folds_work(true, true, true, 5),
        "the last problem stays open"
    );
    assert!(folds_work(true, true, false, 5), "an earlier problem folds");
}

/// The footer says what the turn's work came to, counted as its steps
/// settle, so a frontend that sends its blocks away (ACP) has the same
/// count as one that keeps them: every step, a stopped one too, and the
/// lines of the edits that went through. An end with no start is no step,
/// and the next turn counts from nothing.
#[test]
fn the_footer_counts_the_turns_steps_and_lines_as_its_view_does() {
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
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "never-started".to_string(),
        result: "{}".to_string(),
        held: None,
    });
    turn.apply(&AgentEvent::ToolStart {
        name: "bash".to_string(),
        label: capabilities_core::tool_label("bash", &serde_json::json!({ "command": "sleep 9" })),
        args: serde_json::json!({ "command": "sleep 9" }),
        call_id: "slow".to_string(),
    });
    turn.apply(&text_delta("Renamed it."));
    end(&mut turn);

    let footer = |turn: &Turn| {
        turn.pending_blocks
            .iter()
            .rev()
            .find_map(|block| match block {
                Block::Stats { work, .. } => Some(*work),
                _ => None,
            })
            .expect("a footer")
    };
    let work = footer(&turn);
    assert_eq!(
        work,
        crate::turn::Tally {
            steps: 5,
            added: 2,
            removed: 1
        },
        "the edit, three reads and the call that never ended"
    );
    let [view] = turn.turns().try_into().expect("one turn");
    assert_eq!((view.steps, view.added, view.removed), (5, 2, 1));

    ask(&mut turn, "and now?");
    turn.apply(&text_delta("Nothing to do."));
    end(&mut turn);
    assert_eq!(footer(&turn), crate::turn::Tally::default());
}

/// A conversation read back from a saved session copies as one that ran:
/// `/copy` the last answer, `/copy 2` the one before. A last turn with no
/// answer is passed over, as a turn of steps alone is live.
#[test]
fn copy_after_a_replay_takes_the_last_answer_read_back() {
    let mut turn = idle();
    turn.replay_saved("first?".to_string(), "One.".to_string());
    turn.replay_saved("second?".to_string(), "Two.".to_string());
    assert_eq!(turn.answer_back(1).as_deref(), Some("Two."));
    assert_eq!(turn.answer_back(2).as_deref(), Some("One."));
    assert_eq!(turn.answer_count(), 2);

    turn.replay_saved("third?".to_string(), String::new());
    assert_eq!(turn.answer_count(), 2);
    assert_eq!(turn.answer_back(1).as_deref(), Some("Two."));
    assert_eq!(turn.answer_back(2).as_deref(), Some("One."));
}
