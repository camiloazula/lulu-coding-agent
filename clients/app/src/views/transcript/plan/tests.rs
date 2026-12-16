//! The transcript plan's tests: the work row, its folds, thoughts, spacing, the last turn.
use agent::AgentEvent;

use super::*;
use crate::conversation::Conversation;

fn text(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

fn call(id: &str, verb: &str, path: &str) -> AgentEvent {
    named(id, "read", verb, path)
}

fn named(id: &str, name: &str, verb: &str, path: &str) -> AgentEvent {
    AgentEvent::ToolStart {
        name: name.to_string(),
        label: agent::ToolLabel {
            verb: verb.to_string(),
            target: agent::model::LabelTarget::Path(path.to_string()),
        },
        args: serde_json::json!({}),
        call_id: id.to_string(),
    }
}

fn end(id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: "{\"code\":\"ok\",\"data\":{\"lines\":3}}".to_string(),
        held: None,
    }
}

fn finish(conversation: &mut Conversation) {
    conversation.apply(&AgentEvent::Done {
        input_tokens: 10,
        output_tokens: 5,
    });
    conversation.apply(&AgentEvent::TurnIdle);
}

/// `steps` single steps the turn ran (alternating tools so none fold).
fn ran(conversation: &mut Conversation, steps: usize) {
    for n in 0..steps {
        let id = format!("s{n}");
        let (name, verb) = if n % 2 == 0 {
            ("read", "Read")
        } else {
            ("bash", "Run")
        };
        conversation.apply(&named(&id, name, verb, "a.rs"));
        conversation.apply(&end(&id));
    }
}

/// A finished turn whose work is `reads` single steps (alternating verbs
/// so none fold) before its answer, then another that is still running.
fn worked(reads: usize) -> TranscriptFrame {
    let mut conversation = Conversation::default();
    conversation.begin("first".to_string());
    for n in 0..reads {
        let id = format!("s{n}");
        // Alternate the tool so that no three reads fold into one row.
        let (name, verb) = if n % 2 == 0 {
            ("read", "Read")
        } else {
            ("bash", "Run")
        };
        conversation.apply(&named(&id, name, verb, "a.rs"));
        conversation.apply(&end(&id));
    }
    conversation.apply(&text("Answered."));
    finish(&mut conversation);
    conversation.begin("second".to_string());
    conversation.apply(&text("Working."));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    frame
}

#[test]
fn the_work_of_a_finished_turn_that_is_not_the_last_is_one_row() {
    let frame = worked(4);
    let rows = plan(&frame, 0, &Opened::default());
    let places: Vec<RowId> = rows.iter().map(|row| row.place).collect();
    assert_eq!(
        places,
        [
            RowId::Block(0, 0),
            RowId::Work(0),
            RowId::Block(0, 5),
            RowId::Block(0, 6),
            RowId::Block(1, 0),
            RowId::Block(1, 1)
        ],
        "the message, the work, the answer and the footer; the last turn open"
    );
}

#[test]
fn a_reveal_opens_work_that_folds_and_forgets_a_turn_that_has_none() {
    let frame = worked(4);
    let mut opened = Opened::default();
    opened.reveal(&frame, 0);
    assert!(opened.turns.contains(&0), "its work folds, so it is opened");
    let rows = plan(&frame, 0, &opened);
    assert!(
        rows.iter().any(|row| row.place == RowId::Block(0, 1)),
        "the work's rows are drawn in place"
    );
    assert_eq!(rows[0].place, RowId::Block(0, 0), "its message is first");
    // The last turn is still running: it is drawn open, nothing to
    // remember.
    let mut opened = Opened::default();
    opened.reveal(&frame, 1);
    assert!(opened.turns.is_empty(), "so it does not come back open");
    // Once it is done its work folds, and a reveal opens it as for any.
    let mut conversation = Conversation::default();
    conversation.begin("only".to_string());
    ran(&mut conversation, 4);
    conversation.apply(&text("Answered."));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let mut opened = Opened::default();
    opened.reveal(&frame, 0);
    assert!(opened.turns.is_empty(), "running: not remembered");
    finish(&mut conversation);
    frame.sync(&conversation.turns());
    opened.reveal(&frame, 0);
    assert!(opened.turns.contains(&0), "done: opened");
    conversation.begin("next".to_string());
    frame.sync(&conversation.turns());
    assert_eq!(
        folded_work(&frame, 0, &opened),
        None,
        "it stays open when another turn begins"
    );
}

#[test]
fn the_work_opens_in_place_and_shuts_again() {
    let frame = worked(4);
    let mut opened = Opened::default();
    let shut = plan(&frame, 0, &opened);
    opened.turns.insert(0);
    let open = plan(&frame, 0, &opened);
    let places: Vec<RowId> = open.iter().map(|row| row.place).collect();
    assert_eq!(places[1], RowId::Work(0));
    assert_eq!(
        places[2..6],
        [
            RowId::Block(0, 1),
            RowId::Block(0, 2),
            RowId::Block(0, 3),
            RowId::Block(0, 4)
        ],
        "its own rows, in place"
    );
    assert!(
        open.iter()
            .filter(|row| matches!(row.place, RowId::Block(0, 1..=4)))
            .all(|row| row.inside),
        "behind the rule"
    );
    assert!(
        open.iter()
            .filter(|row| !matches!(row.place, RowId::Block(0, 1..=4)))
            .all(|row| !row.inside),
        "and nothing else"
    );
    assert_ne!(
        open[1].stamp, shut[1].stamp,
        "the work row turned its chevron"
    );
    let opening = change(&shut, &open);
    assert_eq!(opening.remeasure, [1]);
    assert_eq!(opening.splices, [(2..2, 4)]);
    let closing = change(&open, &shut);
    assert_eq!(closing.remeasure, [1]);
    assert_eq!(closing.splices, [(2..6, 0)]);
}

#[test]
fn work_of_fewer_than_three_rows_and_a_running_turn_are_left_as_they_are() {
    let frame = worked(2);
    assert_eq!(foldable_work(&frame, 0), None, "two steps are two rows");
    let rows = plan(&frame, 0, &Opened::default());
    assert!(rows.iter().all(|row| !matches!(row.place, RowId::Work(_))));
    let frame = worked(4);
    assert_eq!(foldable_work(&frame, 1), None, "the turn that runs");
    assert!(foldable_work(&frame, 0).is_some());
    let shut = folded_work(&frame, 0, &Opened::default()).unwrap();
    assert!(shut.contains(&2), "the work is shut");
    assert!(!shut.contains(&5), "the answer is not");
    assert_eq!(folded_work(&frame, 1, &Opened::default()), None);
    let mut opened = Opened::default();
    opened.turns.insert(0);
    assert_eq!(folded_work(&frame, 0, &opened), None, "opened");
}

#[test]
fn a_turn_with_no_step_has_no_work_row_and_a_saved_one_neither() {
    let mut conversation = Conversation::default();
    conversation.begin("first".to_string());
    conversation.apply(&text("Answered."));
    finish(&mut conversation);
    conversation.begin("second".to_string());
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let rows = plan(&frame, 0, &Opened::default());
    let places: Vec<RowId> = rows.iter().map(|row| row.place).collect();
    assert_eq!(
        places,
        [
            RowId::Block(0, 0),
            RowId::Block(0, 1),
            RowId::Block(0, 2),
            RowId::Block(1, 0)
        ]
    );
}

#[test]
fn a_saved_session_says_what_it_keeps_once_above_its_turns() {
    let mut conversation = Conversation::default();
    conversation.replay(
        crate::conversation::saved_turns(&[
            agent::model::Message::user("first"),
            agent::model::Message::assistant_text("One."),
            agent::model::Message::user("second"),
            agent::model::Message::assistant_text("Two."),
        ]),
        &agent::turn::trace::Recorded::default(),
    );
    conversation.begin("now".to_string());
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let rows = plan(&frame, 1, &Opened::default());
    let places: Vec<RowId> = rows.iter().map(|row| row.place).collect();
    assert_eq!(
        places[..4],
        [
            RowId::Notice(0),
            RowId::Saved,
            RowId::Block(0, 0),
            RowId::Block(0, 1)
        ]
    );
    assert_eq!(
        places
            .iter()
            .filter(|place| **place == RowId::Saved)
            .count(),
        1
    );
}

#[test]
fn a_failed_turn_keeps_its_message_and_problem_and_folds_only_its_work() {
    let mut conversation = Conversation::default();
    conversation.begin("first".to_string());
    for (id, name, verb) in [
        ("a", "read", "Read"),
        ("b", "bash", "Run"),
        ("c", "read", "Read"),
    ] {
        conversation.apply(&named(id, name, verb, "a.rs"));
        conversation.apply(&end(id));
    }
    conversation.apply(&AgentEvent::Error {
        message: "connection refused".to_string(),
        source: agent::AgentErrorSource::Run,
    });
    conversation.apply(&AgentEvent::TurnIdle);
    conversation.begin("second".to_string());
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    assert!(frame.turns[0].done && frame.turns[0].problem);
    let rows = plan(&frame, 0, &Opened::default());
    let places: Vec<RowId> = rows.iter().map(|row| row.place).collect();
    assert_eq!(
        places[..3],
        [RowId::Block(0, 0), RowId::Work(0), RowId::Block(0, 4)],
        "message, work, then the problem where the answer would be"
    );
    assert!(matches!(
        &*frame.turns[0].blocks[4].block,
        Block::Failed { .. }
    ));
}

#[test]
fn three_reads_are_one_row_and_unfold_into_three() {
    let mut conversation = Conversation::default();
    conversation.begin("read them".to_string());
    for (id, path) in [("a", "a.rs"), ("b", "b.rs"), ("c", "c.rs")] {
        conversation.apply(&call(id, "Read", path));
        conversation.apply(&end(id));
    }
    conversation.apply(&text("Read."));
    finish(&mut conversation);
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let shut = plan(&frame, 0, &Opened::default());
    let places: Vec<RowId> = shut.iter().map(|row| row.place).collect();
    assert_eq!(
        places,
        [
            RowId::Block(0, 0),
            RowId::Block(0, 1),
            RowId::Block(0, 2),
            RowId::Block(0, 3)
        ]
    );
    let mut opened = Opened::default();
    opened.folds.insert((0, 1));
    let open = plan(&frame, 0, &opened);
    assert_eq!(open.len(), 7);
    assert_eq!(open[2].place, RowId::Member(0, 1, 0));
    assert_ne!(open[1].stamp, shut[1].stamp, "the fold row changed");
    // The fold's row stays a row, measured again, so a reader whose view
    // starts inside it keeps their place; its reads come in below it.
    let opening = change(&shut, &open);
    assert_eq!(opening.remeasure, [1]);
    assert_eq!(opening.splices, [(2..2, 3)]);
    let closing = change(&open, &shut);
    assert_eq!(closing.remeasure, [1]);
    assert_eq!(closing.splices, [(2..5, 0)]);
}

#[test]
fn rows_are_spaced_by_what_they_are() {
    let frame = worked(4);
    let mut opened = Opened::default();
    opened.turns.insert(0);
    let rows = plan(&frame, 1, &opened);
    let gap = |at: usize| rows[at].gap.to_bits();
    assert_eq!(gap(0), 0f32.to_bits(), "the first row has nothing above it");
    assert_eq!(BETWEEN_TURNS.to_bits(), 28f32.to_bits());
    assert_eq!(gap(1), BETWEEN_TURNS.to_bits(), "a turn after a notice");
    assert_eq!(gap(2), BETWEEN.to_bits(), "the work row under the message");
    assert_eq!(gap(3), BETWEEN_STEPS.to_bits(), "a step under the work row");
    assert_eq!(gap(4), BETWEEN_STEPS.to_bits(), "and the next");
    assert_eq!(gap(7), BETWEEN.to_bits(), "the answer under the work");
    assert_eq!(gap(9), BETWEEN_TURNS.to_bits(), "the next turn");
}

/// A finished turn of `reads` alternating steps, a thought after the last
/// one, then its answer; another turn is running after it.
fn thought_after(reads: usize) -> TranscriptFrame {
    let mut conversation = Conversation::default();
    conversation.begin("first".to_string());
    for n in 0..reads {
        let id = format!("s{n}");
        let (name, verb) = if n % 2 == 0 {
            ("read", "Read")
        } else {
            ("bash", "Run")
        };
        conversation.apply(&named(&id, name, verb, "a.rs"));
        conversation.apply(&end(&id));
    }
    conversation.apply(&AgentEvent::ThinkingDelta {
        data: "that is enough".to_string(),
    });
    conversation.apply(&text("Answered."));
    finish(&mut conversation);
    conversation.begin("second".to_string());
    conversation.apply(&text("Working."));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    frame
}

/// The work runs up to the answer: a thought after the last step is in
/// it, so it folds with it, counts toward the rule of three, and shows
/// behind the rule once opened, with the answer outside it.
#[test]
fn a_thought_after_the_last_step_folds_and_opens_with_the_work() {
    let frame = thought_after(4);
    let turn = &frame.turns[0];
    assert!(matches!(&*turn.blocks[5].block, Block::Thinking { .. }));
    assert_eq!(turn.work, 1..6, "the four steps and the thought");
    let places = |opened: &Opened| -> Vec<RowId> {
        plan(&frame, 0, opened)
            .iter()
            .map(|row| row.place)
            .collect()
    };
    assert_eq!(
        places(&Opened::default())[..4],
        [
            RowId::Block(0, 0),
            RowId::Work(0),
            RowId::Block(0, 6),
            RowId::Block(0, 7)
        ],
        "the thought is folded away: message, work, answer, footer"
    );
    let mut opened = Opened::default();
    opened.reveal(&frame, 0);
    assert!(opened.turns.contains(&0));
    let rows = plan(&frame, 0, &opened);
    let inside: Vec<RowId> = rows
        .iter()
        .filter(|row| row.inside)
        .map(|row| row.place)
        .collect();
    assert_eq!(
        inside,
        [
            RowId::Block(0, 1),
            RowId::Block(0, 2),
            RowId::Block(0, 3),
            RowId::Block(0, 4),
            RowId::Block(0, 5)
        ],
        "behind the rule up to the thought"
    );
    let at = |place: RowId| rows.iter().find(|row| row.place == place).unwrap();
    assert_eq!(
        at(RowId::Block(0, 5)).gap.to_bits(),
        BETWEEN_STEPS.to_bits(),
        "a thought is a step"
    );
    assert_eq!(
        at(RowId::Block(0, 6)).gap.to_bits(),
        BETWEEN.to_bits(),
        "the answer under the work"
    );
    assert!(
        !at(RowId::Block(0, 6)).inside,
        "the answer is outside the rule"
    );
    // The answer is drawn whether the work is open or not, so it is linked.
    assert_eq!(folded_work(&frame, 0, &Opened::default()), Some(1..6));
    assert!(!folded_work(&frame, 0, &Opened::default())
        .unwrap()
        .contains(&6));
}

/// Two steps and a thought are three rows of work: they fold, as the
/// same three steps do, and a turn with only a thought has no work row.
#[test]
fn a_thought_counts_toward_the_rule_of_three() {
    let frame = thought_after(2);
    assert_eq!(frame.turns[0].work, 1..4);
    let rows = plan(&frame, 0, &Opened::default());
    assert!(rows.iter().any(|row| row.place == RowId::Work(0)));
    let frame = thought_after(1);
    assert_eq!(foldable_work(&frame, 0), None, "a step and a thought");

    let mut conversation = Conversation::default();
    conversation.begin("first".to_string());
    conversation.apply(&AgentEvent::ThinkingDelta {
        data: "hm".to_string(),
    });
    conversation.apply(&text("Answered."));
    finish(&mut conversation);
    conversation.begin("second".to_string());
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    assert!(frame.turns[0].work.is_empty(), "a lone thought is no work");
    let rows = plan(&frame, 0, &Opened::default());
    assert!(rows.iter().all(|row| !matches!(row.place, RowId::Work(_))));
}

#[test]
fn an_event_changes_only_the_rows_it_touched() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    conversation.apply(&call("a", "Read", "a.rs"));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let before = plan(&frame, 0, &Opened::default());
    conversation.apply(&end("a"));
    frame.sync(&conversation.turns());
    let settled = plan(&frame, 0, &Opened::default());
    let change_set = change(&before, &settled);
    assert!(change_set.splices.is_empty());
    assert_eq!(change_set.remeasure, [1], "the step settled");
    conversation.apply(&text("Done."));
    frame.sync(&conversation.turns());
    let answered = plan(&frame, 0, &Opened::default());
    let change_set = change(&settled, &answered);
    assert_eq!(change_set.splices, [(2..2, 1)], "one row appended");
    assert!(change_set.remeasure.is_empty());
    assert_eq!(change(&answered, &answered).splices, []);
}

/// The places of the rows of `frame`, for what the list shows.
fn places(frame: &TranscriptFrame, opened: &Opened) -> Vec<RowId> {
    plan(frame, 0, opened).iter().map(|row| row.place).collect()
}

/// The last turn folds its work once its answer is done, and not before:
/// while it runs (or waits on a question, which is the turn running) its
/// steps stay in view.
#[test]
fn the_last_turn_folds_once_it_is_done_and_not_while_it_runs() {
    let mut conversation = Conversation::default();
    conversation.begin("only".to_string());
    ran(&mut conversation, 4);
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    assert!(!frame.turns[0].done);
    assert_eq!(foldable_work(&frame, 0), None, "its steps stay visible");
    conversation.apply(&text("Answered."));
    frame.sync(&conversation.turns());
    assert_eq!(foldable_work(&frame, 0), None, "answering is not done");
    assert!(places(&frame, &Opened::default()).contains(&RowId::Block(0, 1)));
    // The footer is written, but the turn is over at its idle.
    conversation.apply(&AgentEvent::Done {
        input_tokens: 10,
        output_tokens: 5,
    });
    frame.sync(&conversation.turns());
    assert_eq!(foldable_work(&frame, 0), None, "not idle yet");
    conversation.apply(&AgentEvent::TurnIdle);
    frame.sync(&conversation.turns());
    assert_eq!(foldable_work(&frame, 0), Some(1..5));
    assert_eq!(
        places(&frame, &Opened::default()),
        [
            RowId::Block(0, 0),
            RowId::Work(0),
            RowId::Block(0, 5),
            RowId::Block(0, 6)
        ],
        "message, work row, answer, footer"
    );
}

/// What the finishing does to the list: the steps leave in one splice
/// after the work row, so the list can keep the reader's place. The
/// answer's last words, the footer and the idle come in one frame, as one
/// batch of the agent's events: the answer is kept and measured again, not
/// replaced, so a reader inside it stays where they are.
#[test]
fn a_turn_that_finishes_swaps_its_steps_for_the_work_row() {
    let mut conversation = Conversation::default();
    conversation.begin("only".to_string());
    ran(&mut conversation, 4);
    conversation.apply(&text("Answered"));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let running = plan(&frame, 0, &Opened::default());
    conversation.apply(&text("."));
    finish(&mut conversation);
    frame.sync(&conversation.turns());
    let done = plan(&frame, 0, &Opened::default());
    let change_set = change(&running, &done);
    assert_eq!(running.len(), 6, "message, four steps, answer");
    assert_eq!(done.len(), 4, "message, work, answer, footer");
    assert_eq!(
        change_set.splices,
        [(1..5, 1), (6..6, 1)],
        "the steps go for the work row, the footer comes in under the answer"
    );
    assert_eq!(
        change_set.remeasure,
        [2],
        "the answer, grown, is measured again"
    );
}

/// A last turn that ended in a problem keeps its steps in view, for the
/// ones that stopped or failed (an early end or a lost agent are problems
/// the same way, `FrameTurn::problem`); an earlier
/// turn that ended so folds its work and keeps its problem block.
#[test]
fn a_last_turn_that_ended_in_a_problem_stays_open() {
    let problems: [(&str, AgentEvent); 2] = [
        (
            "failed",
            AgentEvent::Error {
                message: "connection refused".to_string(),
                source: agent::AgentErrorSource::Run,
            },
        ),
        (
            "stopped",
            AgentEvent::Error {
                message: String::new(),
                source: agent::AgentErrorSource::Cancel,
            },
        ),
    ];
    for (name, event) in problems {
        let mut conversation = Conversation::default();
        conversation.begin("only".to_string());
        ran(&mut conversation, 4);
        conversation.apply(&event);
        conversation.apply(&AgentEvent::TurnIdle);
        let mut frame = TranscriptFrame::default();
        frame.sync(&conversation.turns());
        assert!(frame.turns[0].done && frame.turns[0].problem, "{name}");
        assert_eq!(foldable_work(&frame, 0), None, "{name}: open");
        assert!(
            places(&frame, &Opened::default()).contains(&RowId::Block(0, 2)),
            "{name}: its steps are in view"
        );
        conversation.begin("next".to_string());
        frame.sync(&conversation.turns());
        assert_eq!(
            foldable_work(&frame, 0),
            Some(1..5),
            "{name}: once not last"
        );
    }
}

/// The person's click on the last turn's work row holds across every redraw
/// of the turn, and a `!cmd` printed after its footer is neither work nor
/// a reason to fold or open it again.
#[test]
fn the_last_turn_opened_by_the_person_stays_open() {
    let mut conversation = Conversation::default();
    conversation.begin("only".to_string());
    ran(&mut conversation, 4);
    conversation.apply(&text("Answered."));
    finish(&mut conversation);
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    assert!(places(&frame, &Opened::default()).contains(&RowId::Work(0)));
    let mut opened = Opened::default();
    opened.turns.insert(0);
    let open = places(&frame, &opened);
    assert!(open.contains(&RowId::Block(0, 1)), "its steps are in place");
    // Redrawn after a command's output lands in the turn.
    conversation.push_blocks([Block::ToolCall {
        call_id: "local-command-1".to_string(),
        name: agent::turn::LOCAL_RUN.to_string(),
        label: agent::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: agent::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(30),
    }]);
    frame.sync(&conversation.turns());
    assert_eq!(frame.turns[0].work, 1..5, "the `!cmd` is not work");
    let again = places(&frame, &opened);
    assert_eq!(again[..open.len()], open[..], "still open");
    assert_eq!(again.last(), Some(&RowId::Block(0, 7)), "the `!cmd`");
    // Shut by a second click, it folds, with the `!cmd` after the footer.
    opened.turns.remove(&0);
    let shut = places(&frame, &opened);
    assert_eq!(
        shut,
        [
            RowId::Block(0, 0),
            RowId::Work(0),
            RowId::Block(0, 5),
            RowId::Block(0, 6),
            RowId::Block(0, 7)
        ]
    );
    // The next turn begins: what the person opened stays as they left it.
    opened.turns.insert(0);
    conversation.begin("next".to_string());
    frame.sync(&conversation.turns());
    assert_eq!(folded_work(&frame, 0, &opened), None);
}

/// The splices of a change, made last first on the old rows, give as many
/// rows as the new list has, and every row neither spliced in nor measured
/// again is already the new one: over a
/// turn that runs, finishes, is opened and shut, and is followed by
/// another.
#[test]
fn a_change_made_on_the_old_rows_gives_the_new() {
    fn made(old: &[PlanRow], new: &[PlanRow]) {
        let change_set = change(old, new);
        // A row the list measures anew is `None` until it is drawn.
        let mut rows: Vec<Option<PlanRow>> = old.iter().copied().map(Some).collect();
        for (range, count) in change_set.splices.iter().rev() {
            rows.splice(range.clone(), std::iter::repeat_n(None, *count));
        }
        assert_eq!(rows.len(), new.len(), "{change_set:?}");
        for at in &change_set.remeasure {
            rows[*at] = None;
        }
        for (at, (row, new)) in rows.iter().zip(new).enumerate() {
            if let Some(row) = row {
                assert_eq!(row, new, "row {at} is kept as it is: {change_set:?}");
            }
        }
    }
    let mut conversation = Conversation::default();
    conversation.begin("first".to_string());
    let mut frame = TranscriptFrame::default();
    let mut shown: Vec<PlanRow> = Vec::new();
    let mut step = |conversation: &Conversation, opened: &Opened, shown: &mut Vec<PlanRow>| {
        frame.sync(&conversation.turns());
        let rows = plan(&frame, 0, opened);
        made(shown, &rows);
        *shown = rows;
    };
    let shut = Opened::default();
    step(&conversation, &shut, &mut shown);
    ran(&mut conversation, 4);
    step(&conversation, &shut, &mut shown);
    conversation.apply(&text("Answered"));
    step(&conversation, &shut, &mut shown);
    conversation.apply(&text("."));
    finish(&mut conversation);
    step(&conversation, &shut, &mut shown);
    let mut open = Opened::default();
    open.turns.insert(0);
    step(&conversation, &open, &mut shown);
    step(&conversation, &shut, &mut shown);
    conversation.begin("second".to_string());
    ran(&mut conversation, 3);
    step(&conversation, &shut, &mut shown);
    conversation.apply(&text("Again."));
    finish(&mut conversation);
    step(&conversation, &open, &mut shown);
}
