//! Turn tests of what the forwarder relays: tags, rejected streams, compaction, progress, hooks.

use super::*;

/// Events through the forwarder: the text the frontends got, in order with
/// the other events' names.
async fn forwarded(events: Vec<RunEvent<String>>) -> Vec<String> {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in events {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;
    let mut seen = Vec::new();
    while let Some(event) = event_rx.recv().await {
        seen.push(match event {
            AgentEvent::TextDelta { data } => format!("text:{data}"),
            AgentEvent::ToolStart { name, .. } => format!("tool:{name}"),
            other => panic!("unexpected event: {other:?}"),
        });
    }
    seen
}

fn tool_start() -> RunEvent<String> {
    RunEvent::ToolStart {
        name: "read_file".into(),
        label: model::ToolLabel {
            verb: "Read".into(),
            target: model::LabelTarget::None,
        },
        args: serde_json::json!({}),
        call_id: "call-1".into(),
    }
}

/// A tag quoted in code is the reply's text, on every frontend: the
/// forwarder is the one place all three read the stream from.
#[tokio::test]
async fn a_tag_quoted_in_code_reaches_the_frontends() {
    let seen = forwarded(vec![
        RunEvent::TextDelta("Write `<think".into()),
        RunEvent::TextDelta("ing>` to think.\n```\n<tool_call>\n".into()),
        RunEvent::TextDelta("```\n<thinking>hidden</thinking>done".into()),
    ])
    .await;
    let text: String = seen
        .iter()
        .filter_map(|event| event.strip_prefix("text:"))
        .collect();
    assert_eq!(
        text,
        "Write `<thinking>` to think.\n```\n<tool_call>\n```\ndone"
    );
}

/// A mention of a tag that never closes is let go when the response that made
/// it ends in a tool call, so the next response is not swallowed or held back
/// by it.
#[tokio::test]
async fn an_unclosed_mention_does_not_outlive_its_response() {
    let seen = forwarded(vec![
        RunEvent::TextDelta("The <thinking> tag opens a block. I'll look.".into()),
        tool_start(),
        RunEvent::TextDelta("Found it.".into()),
    ])
    .await;
    assert_eq!(
        seen,
        [
            "text:The ",
            "text: tag opens a block. I'll look.",
            "tool:read_file",
            "text:Found it."
        ]
    );
}

/// Run `events` through the forwarder: the text the frontends got, and the
/// `draft_solid_bytes` of the one rejection among them.
async fn forwarded_rejection(events: Vec<RunEvent<String>>) -> (String, Option<usize>) {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in events {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;
    let mut text = String::new();
    let mut solid = None;
    while let Some(event) = event_rx.recv().await {
        match event {
            AgentEvent::TextDelta { data } => text.push_str(&data),
            AgentEvent::DraftRejected {
                draft_solid_bytes, ..
            } => solid = Some(draft_solid_bytes),
            other => panic!("unexpected event: {other:?}"),
        }
    }
    (text, solid.expect("a rejection was forwarded"))
}

fn stream_rejected(draft_bytes: Option<usize>) -> RunEvent<String> {
    RunEvent::FinishRejected {
        capability: "lulu".to_string(),
        reason: "the reply was stopped while the model was still thinking".to_string(),
        draft_bytes,
    }
}

/// The run counts the stream it stopped in raw bytes, but the frontends hold
/// the text the leak filter let through and find the draft by the bytes of it
/// that are not whitespace: the count is translated, so a leaked closing tag
/// in the draft, or text the filter still holds when the notice comes, does
/// not make a frontend take back text of the reply the run keeps (#319).
#[tokio::test]
async fn a_rejected_streams_count_is_in_the_filtered_text_the_frontends_hold() {
    // The first stream's text, then the stream the run stopped, with a leaked
    // closing tag that is stripped: "ld draft" reached the frontends.
    let draft = "ld </think>draft";
    let (text, solid) = forwarded_rejection(vec![
        RunEvent::TextDelta("Hello wor".into()),
        RunEvent::TextDelta(draft.into()),
        stream_rejected(Some(draft.len())),
    ])
    .await;
    assert_eq!(text, "Hello world draft");
    assert_eq!(solid, Some(7));
    let mut held = text;
    let taken = crate::present::take_draft(&mut held, solid.unwrap());
    assert_eq!((held.as_str(), taken.as_str()), ("Hello wor", "ld draft"));

    // The filter holds `[Call` back (it could open a leaked marker) until the
    // rejection: it is the draft's, and sent before the notice.
    let draft = "ld draft [Call";
    let (text, solid) = forwarded_rejection(vec![
        RunEvent::TextDelta("Hello wor".into()),
        RunEvent::TextDelta(draft.into()),
        stream_rejected(Some(draft.len())),
    ])
    .await;
    assert_eq!(text, "Hello world draft [Call");
    let mut held = text;
    let taken = crate::present::take_draft(&mut held, solid.unwrap());
    assert_eq!(
        (held.as_str(), taken.as_str()),
        ("Hello wor", "ld draft [Call")
    );
}

/// A stopped stream the leak filter let nothing of through (a lone closing tag)
/// has no draft to set apart: no rejection reaches the frontends.
#[tokio::test]
async fn a_stopped_stream_that_showed_nothing_is_not_a_draft() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    for event in [
        RunEvent::TextDelta("</think>".into()),
        stream_rejected(Some("</think>".len())),
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;
    assert!(
        event_rx.recv().await.is_none(),
        "nothing was shown, so nothing is rejected"
    );
}

/// A rejection of the whole answer carries no count: the frontends take back
/// all of the text they hold.
#[tokio::test]
async fn a_rejection_of_the_whole_answer_has_no_count() {
    let (text, solid) = forwarded_rejection(vec![
        RunEvent::TextDelta("Hello wor".into()),
        RunEvent::TextDelta("ld".into()),
        stream_rejected(None),
    ])
    .await;
    assert_eq!(text, "Hello world");
    assert_eq!(solid, None);
}

/// A compaction inside the turn reaches the frontends as a compaction,
/// marked as in the turn.
#[tokio::test]
async fn forwarder_relays_an_in_turn_compaction() {
    let (run_tx, run_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(4);
    run_tx
        .send(RunEvent::Compacting)
        .await
        .expect("forwarder input is open");
    run_tx
        .send(RunEvent::Compacted {
            before: 30,
            after: 2,
            summary: None,
        })
        .await
        .expect("forwarder input is open");
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::Compacting)
    ));
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::Compacted {
            before: 30,
            after: 2,
            in_turn: true,
            summary: None,
        })
    ));
}

/// The lines a running tool printed reach the frontends as their own event,
/// in order with the call's start and end.
#[tokio::test]
async fn forwarder_relays_a_tools_progress_between_its_start_and_end() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let args = serde_json::json!({ "command": "make" });
    for event in [
        RunEvent::ToolStart {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &args),
            args,
            call_id: "c1".to_string(),
        },
        RunEvent::ToolProgress {
            call_id: "c1".to_string(),
            chunk: "one\n".to_string(),
            spent: false,
        },
        RunEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: "{}".to_string(),
            held: None,
        },
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut seen = Vec::new();
    while let Some(event) = event_rx.recv().await {
        seen.push(match event {
            AgentEvent::ToolStart { .. } => "start".to_string(),
            AgentEvent::ToolProgress { call_id, chunk, .. } => format!("{call_id} {chunk:?}"),
            AgentEvent::ToolEnd { .. } => "end".to_string(),
            other => panic!("unexpected event: {other:?}"),
        });
    }
    assert_eq!(seen, ["start", "c1 \"one\\n\"", "end"]);
}

/// A slow hook's word and the end of it are relayed as their own events, in
/// the order the run said them, around the calls' own.
#[tokio::test]
async fn forwarder_relays_a_hooks_word_and_its_end_in_order() {
    let (run_tx, run_rx) = mpsc::channel(16);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let args = serde_json::json!({ "path": "b" });
    for event in [
        RunEvent::HookRunning {
            label: Some("Checking the call".to_string()),
        },
        RunEvent::ToolArgsRewritten {
            call_id: "c1".to_string(),
            label: capabilities_core::tool_label("read", &args),
            args,
        },
        RunEvent::HookRunning { label: None },
    ] {
        run_tx.send(event).await.expect("forwarder input is open");
    }
    drop(run_tx);
    forward_agent_events(run_rx, event_tx).await;

    let mut seen = Vec::new();
    while let Some(event) = event_rx.recv().await {
        seen.push(match event {
            AgentEvent::HookRunning { label } => format!("hook {label:?}"),
            AgentEvent::ToolArgsRewritten { call_id, .. } => format!("rewritten {call_id}"),
            other => panic!("unexpected event: {other:?}"),
        });
    }
    assert_eq!(
        seen,
        [
            "hook Some(\"Checking the call\")",
            "rewritten c1",
            "hook None"
        ]
    );
}
