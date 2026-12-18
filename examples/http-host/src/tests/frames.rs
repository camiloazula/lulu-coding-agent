//! The progress frames a run's events become.

use super::*;

#[test]
fn a_rejected_draft_is_a_progress_frame() {
    let frame = Frame::progress(agent::RunEvent::FinishRejected {
        capability: "grounding".to_string(),
        reason: "unsupported".to_string(),
        draft_bytes: None,
    })
    .expect("the client learns the streamed text was a draft");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({"type": "finish_rejected", "capability": "grounding", "reason": "unsupported"})
    );
}

/// A rejection of one stream's text says how much of the text sent it is, so
/// a client keeps the reply the run continued.
#[test]
fn a_rejected_stream_says_how_much_of_the_text_it_is() {
    let frame = Frame::progress(agent::RunEvent::FinishRejected {
        capability: "lulu".to_string(),
        reason: "cut".to_string(),
        draft_bytes: Some(12),
    })
    .expect("a progress frame");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({"type": "finish_rejected", "capability": "lulu", "reason": "cut", "draft_bytes": 12})
    );
}

/// A tool call's frame carries its title as a person reads it, beside the
/// tool's name and arguments.
#[test]
fn a_tool_start_frame_carries_the_calls_title() {
    let args = json!({ "path": "." });
    let frame = Frame::progress(agent::RunEvent::ToolStart {
        name: "repo_map".to_string(),
        label: agent::capabilities_core::tool_label("repo_map", &args),
        args: args.clone(),
        call_id: "c1".to_string(),
    })
    .expect("a progress frame");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "tool_start",
            "name": "repo_map",
            "title": "Map project",
            "args": args,
            "call_id": "c1",
        })
    );
}

/// A call a guard of the run held back says so in its `tool_end` frame; any
/// other call's frame has no `held` key.
#[test]
fn a_held_call_says_so_in_its_tool_end_frame() {
    let end = |held| {
        let frame = Frame::progress(agent::RunEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: "r".to_string(),
            held,
        })
        .expect("a progress frame");
        serde_json::to_value(frame).expect("frames serialize")
    };
    assert_eq!(
        end(Some(agent::Held::Repeated)),
        json!({"type": "tool_end", "call_id": "c1", "result": "r", "held": "repeated"})
    );
    assert_eq!(
        end(None),
        json!({"type": "tool_end", "call_id": "c1", "result": "r"})
    );
}

#[test]
fn an_incomplete_run_ends_in_an_incomplete_frame() {
    let ending = agent::TurnIncomplete {
        reason: agent::IncompleteReason::Stalled,
        promised: "Let me read:".to_string(),
        recovery_spent: false,
    };
    assert!(
        Frame::progress(agent::RunEvent::TurnIncomplete(ending.clone())).is_none(),
        "the terminal frame carries it"
    );
    let frame = Frame::terminal(Ok(agent::RunResult {
        end: agent::RunEnd::Incomplete(ending.clone()),
        messages: Vec::new(),
        new_messages: Vec::new(),
        usage: Usage::default(),
    }));
    let frame = serde_json::to_value(frame).expect("frames serialize");
    assert_eq!(frame["type"], "incomplete");
    assert_eq!(frame["reason"], "stalled");
    assert_eq!(frame["promised"], "Let me read:");
    assert_eq!(frame["notice"], ending.notice());
    assert_eq!(frame["history"], json!([]));
}

/// Each response's counted request is a progress frame, and a silent cut
/// carries the line every frontend shows.
#[test]
fn a_counted_request_and_a_cut_are_progress_frames() {
    let frame = Frame::progress(agent::RunEvent::RequestCounted {
        tokens: 1_200,
        window: 32_768,
        split: agent::ContextSplit::default(),
    })
    .expect("a client can follow the context size");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({"type": "context", "tokens": 1200, "window": 32768})
    );
    let frame = Frame::progress(agent::RunEvent::PromptCut {
        expected: 9_100,
        reported: 4_000,
    })
    .expect("a client learns the server cut the conversation");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "prompt_cut",
            "expected": 9100,
            "reported": 4000,
            "notice": "The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit"
        })
    );
    let frame = Frame::progress(agent::RunEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: agent::ThinkingRecovery::ReasoningOff,
    })
    .expect("a client learns the thinking was cut off");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "thinking_cut",
            "thought": 2500,
            "limit": 2000,
            "notice": "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn"
        })
    );
    let frame = Frame::progress(agent::RunEvent::ThinkingRepeat {
        thought: 1_200,
        looped: 300,
        recovery: agent::ThinkingRecovery::ReasoningOff,
    })
    .expect("a client learns the thinking was stopped for repeating itself");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "thinking_repeat",
            "thought": 1200,
            "looped": 300,
            "notice": "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking"
        })
    );
    let frame = Frame::progress(agent::RunEvent::ThinkingRepeat {
        thought: 1_200,
        looped: 300,
        recovery: agent::ThinkingRecovery::Told,
    })
    .expect("a client learns the thinking was stopped and the model told");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "thinking_repeat",
            "thought": 1200,
            "looped": 300,
            "notice": "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer"
        })
    );
    let frame = Frame::progress(agent::RunEvent::RepeatCut {
        dropped: 600,
        bytes: 2_400,
    })
    .expect("a client learns the reply was stopped for repeating itself");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "repeat_cut",
            "dropped": 600,
            "bytes": 2400,
            "notice": "The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
        })
    );
    let frame = Frame::progress(agent::RunEvent::Compacting)
        .expect("a client learns the turn is compacting the conversation");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "compacting",
            "notice": "Compacting the conversation to make room"
        })
    );
    let frame = Frame::progress(agent::RunEvent::Compacted {
        before: 30,
        after: 2,
        summary: None,
    })
    .expect("a client learns the turn compacted the conversation");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "compacted",
            "before": 30,
            "after": 2,
            "notice": "Compacted 30 messages → 2"
        })
    );
}
