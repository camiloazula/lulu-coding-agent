//! What a one-shot run says on stderr: the cuts, a compaction and a setting change.

use super::*;

/// A silent cut is the shared notice on stderr; stdout keeps only the
/// answer.
#[tokio::test]
async fn one_shot_names_a_silent_cut_on_stderr() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::PromptCut {
            expected: 9_100,
            reported: 4_000,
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
    .expect("a cut is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "→ The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit\n"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
}

/// A thinking cut-off is named on stderr with the shared words, never in
/// the answer on stdout.
#[tokio::test]
async fn one_shot_names_a_thinking_cut_off_on_stderr() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: agent::ThinkingRecovery::ReasoningOff,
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
    .expect("a cut-off is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn\n"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
}

/// A thought stopped for repeating itself is named on stderr with the
/// shared words, never in the answer on stdout.
#[tokio::test]
async fn one_shot_names_a_repeating_thought_on_stderr() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: agent::ThinkingRecovery::ReasoningOff,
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
    .expect("a stopped thought is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking\n"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
}

/// A thought stopped where the engine has no off switch says the model
/// was told, on stderr, never in the answer on stdout.
#[tokio::test]
async fn one_shot_names_a_stopped_thought_the_model_was_told_of_on_stderr() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: agent::ThinkingRecovery::Told,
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
    .expect("a stopped thought is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer\n"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
}

/// A repeating reply that was stopped is named on stderr with the shared
/// words, never in the answer on stdout.
#[tokio::test]
async fn one_shot_names_a_repeat_cut_on_stderr() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::TextDelta {
            data: "answerLOOP".to_string(),
        },
        AgentEvent::RepeatCut {
            dropped: 600,
            bytes: 4,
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
    .expect("a repeat cut is a notice, not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped\n"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
}

/// A compaction inside the turn is the shared notice on stderr, as the
/// TUI and the editor say it; one after a turn (housekeeping) prints
/// nothing; stdout carries only the answer either way.
#[tokio::test]
async fn one_shot_says_an_in_turn_compaction_on_stderr() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::Compacting,
        AgentEvent::Compacted {
            before: 30,
            after: 2,
            in_turn: true,
            summary: None,
        },
        AgentEvent::TextDelta {
            data: "answer".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::Compacted {
            before: 9,
            after: 3,
            in_turn: false,
            summary: None,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "s-1".to_string(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a compaction is not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    let err = String::from_utf8(err).unwrap();
    let notice = err
        .find(agent::present::COMPACTING)
        .expect("the notice on stderr");
    let compacted = err
        .find("Compacted 30 messages → 2")
        .expect("the result on stderr");
    assert!(notice < compacted, "the notice first: {err}");
    assert!(err.contains("Compacted 30 messages → 2"), "{err}");
    assert!(!err.contains("Compacted 9"), "{err}");
}

/// A setting change mid-turn is not answer text: stdout carries only the
/// answer, whole, and nothing is reported.
#[tokio::test]
async fn one_shot_keeps_a_setting_change_off_stdout() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(8);
    for event in [
        AgentEvent::TextDelta {
            data: "ans".to_string(),
        },
        AgentEvent::SessionSettingChanged {
            session_id: "s-1".to_string(),
            name: "mode".to_string(),
            value: "bypass".to_string(),
            was: None,
        },
        AgentEvent::TextDelta {
            data: "w".to_string(),
        },
        AgentEvent::SessionSettingChanged {
            session_id: "s-1".to_string(),
            name: agent::EFFORT_SETTING.to_string(),
            value: "high".to_string(),
            was: None,
        },
        AgentEvent::TextDelta {
            data: "er".to_string(),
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
        "s-1".to_string(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("a setting change is not a failure");
    assert_eq!(String::from_utf8(out).unwrap(), "answer\n");
    assert!(err.is_empty());
}
