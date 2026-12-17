//! The transcript's frame: shared blocks, job ties, done and recorded turns, stamps.

use agent::AgentEvent;

use super::*;
use crate::conversation::Conversation;

fn text(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

#[test]
fn a_frame_after_an_event_shares_every_block_the_event_left_alone() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    conversation.apply(&text("One"));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let first = frame.turns[0].blocks[0].block.clone();
    conversation.apply(&text(" two"));
    frame.sync(&conversation.turns());
    assert!(
        Arc::ptr_eq(&first, &frame.turns[0].blocks[0].block),
        "the message was not copied again"
    );
    assert!(matches!(
        &*frame.turns[0].blocks[1].block,
        Block::Text { text } if text == "One two"
    ));
}

/// The frame ties a `wait` to the `bash` step that started its job
/// across turns, by the names the trace gives the steps, and reads
/// again when a step settles.
#[test]
fn the_frame_ties_a_wait_to_the_run_that_started_its_job() {
    use agent::turn::job::JobLink;
    let start = |id: &str, name: &str, args: serde_json::Value| AgentEvent::ToolStart {
        name: name.to_string(),
        label: agent::ToolLabel {
            verb: name.to_string(),
            target: agent::model::LabelTarget::None,
        },
        args,
        call_id: id.to_string(),
    };
    let end = |id: &str, data: serde_json::Value| AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: serde_json::json!({ "code": "ok", "data": data }).to_string(),
        held: None,
    };
    let mut conversation = Conversation::default();
    conversation.begin("verify".to_string());
    conversation.apply(&start(
        "b1",
        "bash",
        serde_json::json!({ "command": "just verify", "background": true }),
    ));
    conversation.apply(&end("b1", serde_json::json!({ "job": 1, "output": "" })));
    conversation.apply(&text("Started."));
    conversation.apply(&AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    });
    conversation.apply(&AgentEvent::TurnIdle);
    // The wait is in the next turn, still running.
    conversation.begin("and?".to_string());
    conversation.apply(&start("w1", "wait", serde_json::json!({})));
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let run = CallRef::new(0, "b1");
    let wait = CallRef::new(1, "w1");
    assert_eq!(
        frame.jobs.of(&wait),
        Some(&JobLink::About {
            command: Some("just verify".to_string()),
            started_by: Some(run.clone()),
        }),
        "a step with no result yet is the nearest earlier job's"
    );
    assert_eq!(
        frame.jobs.of(&run),
        Some(&JobLink::Started {
            job: 1,
            waited_by: vec![wait.clone()]
        })
    );
    conversation.apply(&end(
        "w1",
        serde_json::json!({ "of_job": 1, "command": "just verify", "exit": 0, "output": "" }),
    ));
    frame.sync(&conversation.turns());
    assert_eq!(
        frame.jobs.of(&wait).and_then(|link| match link {
            JobLink::About { started_by, .. } => started_by.clone(),
            JobLink::Started { .. } => None,
        }),
        Some(run),
        "and still, once it settled"
    );
}

/// The job ties are read from calls and their results: a command that
/// prints as it runs, which changes the frame on every sync, leaves them
/// as they were, and a result that arrives does not.
#[test]
fn the_job_ties_are_read_again_for_a_result_and_not_for_a_line_printed() {
    let mut conversation = Conversation::default();
    conversation.begin("verify".to_string());
    conversation.apply(&AgentEvent::ToolStart {
        name: "bash".to_string(),
        label: agent::ToolLabel {
            verb: "Run".to_string(),
            target: agent::model::LabelTarget::None,
        },
        args: serde_json::json!({ "command": "just verify" }),
        call_id: "b1".to_string(),
    });
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let running = frame.jobs_stamp;
    assert!(running.is_some());
    conversation.apply(&AgentEvent::ToolProgress {
        call_id: "b1".to_string(),
        chunk: "Compiling\n".to_string(),
        spent: false,
    });
    frame.sync(&conversation.turns());
    assert_eq!(frame.jobs_stamp, running, "a printed line is not a tie");
    conversation.apply(&AgentEvent::ToolEnd {
        call_id: "b1".to_string(),
        result: serde_json::json!({ "code": "ok", "data": { "job": 1, "output": "" } }).to_string(),
        held: None,
    });
    frame.sync(&conversation.turns());
    assert_ne!(frame.jobs_stamp, running, "a result is");
    assert_eq!(
        frame.jobs.of(&CallRef::new(0, "b1")),
        Some(&job::JobLink::Started {
            job: 1,
            waited_by: Vec::new()
        })
    );
}

#[test]
fn a_done_turn_is_not_read_again_and_the_frame_follows_a_clear() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    conversation.apply(&text("Done."));
    conversation.apply(&AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    });
    conversation.apply(&AgentEvent::TurnIdle);
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    assert!(frame.turns[0].done);
    assert!(frame.turns[0].work.is_empty(), "no step, no work");
    conversation.apply(&AgentEvent::SessionCleared);
    frame.sync(&conversation.turns());
    assert!(frame.turns.is_empty());
}

#[test]
fn a_command_printed_after_a_turn_is_not_the_work_and_not_a_step() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    for (id, name) in [("a", "read"), ("b", "bash"), ("c", "read")] {
        conversation.apply(&AgentEvent::ToolStart {
            name: name.to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::Path("a.rs".to_string()),
            },
            args: serde_json::json!({}),
            call_id: id.to_string(),
        });
        conversation.apply(&AgentEvent::ToolEnd {
            call_id: id.to_string(),
            result: "{\"code\":\"ok\",\"data\":{}}".to_string(),
            held: None,
        });
    }
    conversation.apply(&text("Done."));
    // The footer is written only when something was counted: with none,
    // the turn's end is all there is to tell its work from a `!cmd`.
    conversation.apply(&AgentEvent::Done {
        input_tokens: 0,
        output_tokens: 0,
    });
    conversation.apply(&AgentEvent::TurnIdle);
    conversation.push_blocks([Block::ToolCall {
        call_id: "local-command-1".to_string(),
        name: agent::turn::LOCAL_RUN.to_string(),
        label: agent::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(30),
    }]);
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let turn = &frame.turns[0];
    assert_eq!(turn.blocks.len(), 6, "message, three steps, answer, `!cmd`");
    assert_eq!(turn.work, 1..4, "the three steps alone");
    assert_eq!(turn.steps, 3, "the `!cmd` is not a step the turn took");
}

/// A turn read back from its record folds and says what it did as the
/// turn did live: its steps, and its time (`app.md` §9.4, §13).
#[test]
fn a_recorded_turn_folds_to_the_facts_it_had_live() {
    use agent::model::Message;
    use std::time::{Duration, Instant};

    let step = |id: &str, name: &str| AgentEvent::ToolStart {
        name: name.to_string(),
        label: agent::ToolLabel {
            verb: "Run".to_string(),
            target: agent::model::LabelTarget::Path("a.rs".to_string()),
        },
        args: serde_json::json!({}),
        call_id: id.to_string(),
    };
    let mut scratch = agent::turn::Transcript::new();
    let t0 = Instant::now();
    scratch.set_clock_origin(
        t0,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_431_089),
    );
    let mut at = t0;
    let said = |text: &str| agent::turn::UserMessage {
        text: text.to_string(),
        verb_len: None,
    };
    scratch.begin_at(Some(said("first")), at);
    scratch.apply_at(&text("One."), at);
    scratch.apply_at(&AgentEvent::TurnIdle, at);
    scratch.begin_at(Some(said("second")), at);
    // Alternating tools: no three of them fold into one row.
    for (n, name) in ["read", "bash", "read"].into_iter().enumerate() {
        let id = format!("c{n}");
        scratch.apply_at(&step(&id, name), at);
        at += Duration::from_millis(2_700);
        scratch.apply_at(
            &AgentEvent::ToolEnd {
                call_id: id,
                result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
                held: None,
            },
            at,
        );
    }
    scratch.apply_at(&text("Two."), at);
    scratch.apply_at(&AgentEvent::TurnIdle, at);
    let mut live = TranscriptFrame::default();
    live.sync(&scratch.turns());
    let said_live = crate::views::transcript::turn::work_meta(&live.turns[1]);
    assert!(said_live.starts_with("3 steps"), "{said_live}");

    let recorded = agent::turn::trace::Recorded::of(&scratch, &["r1", "r2"]);
    let run = |message: Message, run: &str| message.stamped(Some(&Arc::from(run)), None);
    let messages = [
        run(Message::user("first"), "r1"),
        run(Message::assistant_text("One."), "r1"),
        run(Message::user("second"), "r2"),
        run(Message::assistant_text("Two."), "r2"),
    ];
    let mut back = Conversation::default();
    back.replay(crate::conversation::saved_turns(&messages), &recorded);
    let mut frame = TranscriptFrame::default();
    frame.sync(&back.turns());
    assert!(!frame.turns[1].saved, "read back from its record");
    assert!(
        crate::views::transcript::plan::foldable_work(&frame, 1).is_some(),
        "a resumed session's last finished turn folds on load"
    );
    back.begin("third".to_string());
    frame.sync(&back.turns());
    assert_eq!(
        crate::views::transcript::turn::work_meta(&frame.turns[1]),
        said_live,
        "the facts it had live"
    );
    assert!(
        crate::views::transcript::plan::foldable_work(&frame, 1).is_some(),
        "three rows of work fold when another turn is the last too"
    );
}

#[test]
fn a_block_that_lands_in_a_turn_that_is_over_is_read() {
    let mut conversation = Conversation::default();
    conversation.begin("q".to_string());
    conversation.apply(&text("Done."));
    conversation.apply(&AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    });
    conversation.apply(&AgentEvent::TurnIdle);
    let mut frame = TranscriptFrame::default();
    frame.sync(&conversation.turns());
    let before = frame.turns[0].blocks.len();
    // An error that arrives after the turn went idle belongs to it.
    conversation.apply(&AgentEvent::Error {
        message: "late".to_string(),
        source: agent::AgentErrorSource::Run,
    });
    frame.sync(&conversation.turns());
    assert!(
        frame.turns[0].blocks.len() > before,
        "the late block is drawn"
    );
}

#[test]
fn a_streamed_text_changes_its_stamp_and_a_settled_one_does_not() {
    let first = Block::Text {
        text: "ab".to_string(),
    };
    let second = Block::Text {
        text: "abc".to_string(),
    };
    assert_ne!(stamp(&first), stamp(&second));
    assert_eq!(stamp(&second), stamp(&second.clone()));
    let multibyte = Block::Text {
        text: "é".repeat(40),
    };
    let _ = stamp(&multibyte);
}

/// The end of a text a frame hashes starts where a character begins, at or
/// after its last 24 bytes: the bytes kept of eight `a`s, a character and
/// `count` `b`s.
#[test]
fn the_end_of_a_text_starts_where_a_character_begins() {
    let kept = ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (20..=24)
                .map(|count| {
                    let text = format!("aaaaaaaa{character}{}", "b".repeat(count));
                    end_of(&text).len().to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        kept,
        "é 24 24 24 23 24, € 24 24 22 23 24, 😀 24 21 22 23 24"
    );
}
