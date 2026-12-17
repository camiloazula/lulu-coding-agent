//! What a one-shot run prints on stdout: the answer alone, and never a draft.

use super::*;

#[test]
fn one_shot_deltas_are_printed_without_terminal_controls() {
    // `run_one_shot` prints each `TextDelta` through this helper with no
    // ratatui buffer in front of stdout, TTY or not.
    let delta = "step 1\x1b]0;owned\x07 done\x1b[2J\r\n\u{202e}next\ttab";
    assert_eq!(
        sanitize::sanitize_text(delta),
        "step 1]0;owned done[2J\nnext\ttab"
    );
    // A clean delta is passed through untouched (and unallocated).
    assert!(matches!(
        sanitize::sanitize_text("plain\n"),
        std::borrow::Cow::Borrowed("plain\n")
    ));
}

/// A call being written is not the answer: stdout holds the text before
/// it and after it, nothing of the call, and nothing reaches `err`.
#[tokio::test]
async fn one_shot_prints_nothing_for_a_call_being_written() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::TextDelta {
            data: "Looking.".to_string(),
        },
        AgentEvent::ToolCalling {
            verb: Some("Read".to_string()),
        },
        AgentEvent::ToolCalling { verb: None },
        AgentEvent::TextDelta {
            data: " Done.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "look".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the turn answers");
    assert_eq!(String::from_utf8(out).unwrap(), "Looking. Done.\n");
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
}

/// A model's newline before each tool call is not the answer: stdout
/// starts with the answer's first word. White space after the
/// answer has begun is the model's own and is kept.
#[tokio::test]
async fn one_shot_prints_no_blank_segment_before_the_answer() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let call = |id: &str| AgentEvent::ToolStart {
        label: registration::label_of("read", &serde_json::json!({"path": "a.rs"})),
        name: "read".to_string(),
        args: serde_json::json!({"path": "a.rs"}),
        call_id: id.to_string(),
    };
    let text = |data: &str| AgentEvent::TextDelta {
        data: data.to_string(),
    };
    for event in [
        text("\n"),
        call("call_1"),
        text("\n\n"),
        call("call_2"),
        text("\n\nThe file has"),
        call("call_3"),
        text("\n"),
        call("call_4"),
        text(" 12 bytes."),
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "count".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the turn answers");
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "The file has\n 12 bytes.\n"
    );
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
}

/// Only the blank lines go: the answer's first line keeps its indentation
/// (an indented code block), and a segment of spaces alone prints nothing.
#[test]
fn a_first_segment_loses_its_blank_lines_and_keeps_its_indent() {
    let printed = |text: &str, started: bool| {
        let mut out = Vec::new();
        let wrote = print_segment(&mut out, &mut text.to_string(), started);
        (String::from_utf8(out).unwrap(), wrote)
    };
    assert_eq!(
        printed("\n \n    code", false),
        ("    code".to_string(), true)
    );
    assert_eq!(printed("    code", false), ("    code".to_string(), true));
    assert_eq!(printed("  \n\t", false), (String::new(), false));
    assert_eq!(printed("  ", false), (String::new(), false));
    assert_eq!(printed("\n next", true), ("\n next".to_string(), true));
}

#[tokio::test]
async fn one_shot_waits_for_true_idle_after_output_done() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(4);
    event_tx
        .send(AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        })
        .await
        .unwrap();
    event_tx.send(AgentEvent::TurnIdle).await.unwrap();

    run_one_shot(&op_tx, &mut event_rx, String::new(), "hello".to_string())
        .await
        .expect("idle boundary completes one-shot");
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}

#[tokio::test]
async fn one_shot_prints_only_the_accepted_answer() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        AgentEvent::TextDelta {
            data: "Let me ".to_string(),
        },
        AgentEvent::TextDelta {
            data: "look.\n".to_string(),
        },
        AgentEvent::ToolStart {
            label: registration::label_of("read", &serde_json::json!({"path": "a.rs"})),
            name: "read".to_string(),
            args: serde_json::json!({"path": "a.rs"}),
            call_id: "call_1".to_string(),
        },
        AgentEvent::TextDelta {
            data: "draft".to_string(),
        },
        AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported\nmore detail".to_string(),
            draft_solid_bytes: None,
        },
        AgentEvent::TextDelta {
            data: "answer".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a rejection is a notice, not a failure");
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Let me look.\nanswer\n",
        "stdout carries the answer, never the draft"
    );
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "↻ grounding rejected this draft: unsupported\n"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}

/// A reply cut at the length limit and continued keeps its first part when
/// the continuation is stopped for thinking too long: only the
/// stopped stream is the draft, so stdout carries the whole reply, joined.
#[tokio::test]
async fn one_shot_keeps_the_earlier_reply_when_its_continuation_is_cut() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        AgentEvent::TextDelta {
            data: "Hello wor".to_string(),
        },
        AgentEvent::TextDelta {
            data: "ld draft".to_string(),
        },
        AgentEvent::DraftRejected {
            capability: "lulu".to_string(),
            reason: "the reply was stopped while the model was still thinking".to_string(),
            draft_solid_bytes: Some(7),
        },
        AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::TextDelta {
            data: "ld!".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a rejection is a notice, not a failure");
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Hello world!\n",
        "the earlier reply stands, the stopped stream's text does not"
    );
    assert!(
        String::from_utf8(err)
            .unwrap()
            .starts_with("↻ lulu rejected this draft"),
        "the draft is a notice on stderr"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}

/// How far a rejected reply reaches is the transcript's: all the text
/// since the last call, though the call's step settled between its pieces.
#[tokio::test]
async fn one_shot_drops_all_the_text_since_the_call_when_the_reply_is_rejected() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let args = serde_json::json!({ "path": "a.rs" });
    for event in [
        AgentEvent::TextDelta {
            data: "Before the call.\n\n".to_string(),
        },
        AgentEvent::ToolStart {
            label: registration::label_of("read", &args),
            name: "read".to_string(),
            args,
            call_id: "c1".to_string(),
        },
        AgentEvent::TextDelta {
            data: "partial".to_string(),
        },
        AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"ok","data":{"lines":1}}"#.to_string(),
            held: None,
        },
        AgentEvent::TextDelta {
            data: " draft".to_string(),
        },
        AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported".to_string(),
            draft_solid_bytes: None,
        },
        AgentEvent::TextDelta {
            data: "Final.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a rejection is a notice, not a failure");
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Before the call.\n\nFinal.\n"
    );
}

/// The agent going away judges nothing: the answer held back is not
/// printed, only the failure, which says so.
#[tokio::test]
async fn one_shot_prints_nothing_it_held_when_the_agent_goes_away() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    event_tx
        .send(AgentEvent::TextDelta {
            data: "a draft the gate may still reject".to_string(),
        })
        .await
        .unwrap();
    drop(event_tx);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let error = run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect_err("the agent went away");
    let error = error.to_string();
    assert!(error.starts_with(TurnProblem::AgentGone.title()));
    assert!(
        error.ends_with("; the unfinished answer was not printed"),
        "{error}"
    );
    assert!(out.is_empty(), "{:?}", String::from_utf8(out));
}

/// The first part of a continued reply is provisional: a gate that then
/// rejects the whole reply takes it back with the rest, so stdout
/// carries only the rewrite.
#[tokio::test]
async fn one_shot_takes_back_the_earlier_reply_when_the_whole_reply_is_rejected() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        AgentEvent::TextDelta {
            data: "Hello wor".to_string(),
        },
        AgentEvent::TextDelta {
            data: "ld draft".to_string(),
        },
        AgentEvent::DraftRejected {
            capability: "lulu".to_string(),
            reason: "the reply was stopped while the model was still thinking".to_string(),
            draft_solid_bytes: Some(7),
        },
        AgentEvent::TextDelta {
            data: "ld!".to_string(),
        },
        AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported".to_string(),
            draft_solid_bytes: None,
        },
        AgentEvent::TextDelta {
            data: "Rewritten.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a rejection is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "Rewritten.\n");
    assert_eq!(String::from_utf8(err).unwrap().lines().count(), 2);
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}

/// Text, a thought, more text, a repeat-cut notice, a prompt-cut notice, then
/// a rejection: no piece reaches stdout, only the accepted answer.
#[tokio::test]
async fn one_shot_drops_a_draft_split_by_a_thought_or_a_notice() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(32);
    for event in [
        AgentEvent::TextDelta {
            data: "First.".to_string(),
        },
        AgentEvent::ThinkingDelta {
            data: "hmm".to_string(),
        },
        AgentEvent::TextDelta {
            data: "Second.LOOP".to_string(),
        },
        AgentEvent::RepeatCut {
            dropped: 600,
            bytes: 4,
        },
        AgentEvent::TextDelta {
            data: "Third.".to_string(),
        },
        AgentEvent::PromptCut {
            expected: 9_100,
            reported: 4_000,
        },
        AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported".to_string(),
            draft_solid_bytes: None,
        },
        AgentEvent::TextDelta {
            data: "Final.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }

    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a rejection is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "Final.\n");
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Shutdown)));
}
