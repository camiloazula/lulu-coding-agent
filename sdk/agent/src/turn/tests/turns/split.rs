//! Turn tests of how a turn splits into its work and what follows, its footer and replays.

use super::*;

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
    let work = view.work_blocks();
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
    assert!(turns[0].work_blocks().is_empty());
    assert_eq!(turns[0].after_work().len(), turns[0].blocks.len() - 1);
    let failed = &turns[1];
    assert_eq!(failed.work_blocks().len(), 1, "the step");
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
            view.work_blocks(),
            [Block::ToolCall { .. }, Block::Thinking { .. }]
        ),
        "{:?}",
        view.work_blocks()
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
        label: crate::commands::shell::local_run_label("x"),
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
    assert!(view.work_blocks().is_empty());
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
        label: crate::commands::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: crate::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(30),
    });

    let turns = turn.turns();
    let view = &turns[0];
    assert!(
        matches!(view.work_blocks(), [Block::ToolCall { name, .. }] if name == "edit"),
        "the edit alone: {:?}",
        view.work_blocks()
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
        label: crate::commands::shell::local_run_label("git status"),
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
        matches!(view.work_blocks(), [Block::ToolCall { name, .. }] if name == "edit"),
        "the edit alone: {:?}",
        view.work_blocks()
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
    use crate::turn::{folds_work, Standing, WORK_FOLDS_AT};
    assert_eq!(WORK_FOLDS_AT, 3);
    assert!(folds_work(
        Standing {
            done: true,
            problem: false,
            last: true,
        },
        3
    ));
    assert!(folds_work(
        Standing {
            done: true,
            problem: false,
            last: false,
        },
        12
    ));
    assert!(
        !folds_work(
            Standing {
                done: true,
                problem: false,
                last: true,
            },
            2
        ),
        "two rows stay as they are"
    );
    assert!(
        !folds_work(
            Standing {
                done: false,
                problem: false,
                last: true,
            },
            5
        ),
        "a running turn is open"
    );
    assert!(
        !folds_work(
            Standing {
                done: true,
                problem: true,
                last: true,
            },
            5
        ),
        "the last problem stays open"
    );
    assert!(
        folds_work(
            Standing {
                done: true,
                problem: true,
                last: false,
            },
            5
        ),
        "an earlier problem folds"
    );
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
