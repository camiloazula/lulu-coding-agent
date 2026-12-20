//! What the editor sees of a turn, pinned whole before the turn's relay is
//! cut into a method per event: every `session/update` of a turn with one
//! of each turn event, in order; the agent going away at each place the
//! relay waits on it; and a permission request answered every way.

use super::*;

/// The updates the editor was sent, one JSON line each, but the command
/// lists a new thread is sent, which are not the turn's.
fn wire(client: &ClientSide) -> String {
    client
        .updates
        .iter()
        .filter(|update| !matches!(update, SessionUpdate::AvailableCommandsUpdate(_)))
        .map(|update| untimed(&serde_json::to_string(update).unwrap()) + "\n")
        .collect()
}

/// `line` with each time it reads (`0ms`, `1.2s`) as `_`: the fake agent
/// runs on the wall clock.
fn untimed(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(|ch: char| ch.is_ascii_digit()) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let number = from
            .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .unwrap_or(from.len());
        let unit = ["ms", "s"].into_iter().find(|unit| {
            from[number..].starts_with(unit)
                && !from[number + unit.len()..].starts_with(|ch: char| ch.is_alphanumeric())
        });
        let after_digit = out.ends_with(|ch: char| ch.is_alphanumeric());
        match unit {
            Some(unit) if !after_digit => {
                out.push('_');
                out.push_str(unit);
                rest = &from[number + unit.len()..];
            }
            _ => {
                out.push_str(&from[..number]);
                rest = &from[number..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A turn with one of each event the relay takes ([`super::super::turn::is_turn_event`]),
/// its call asked about and allowed.
fn every_turn_event() -> Turn {
    let read = Call::new("read", json!({ "path": "a.rs" }), "call_r")
        .returning(r#"{"code":"ok","data":{"content":"one\n"}}"#);
    let rewritten = json!({ "path": "b.rs" });
    let ran = echo_hi().returning(r#"{"summary":"exit=0: hi"}"#);
    let ask = Ask::new(bash_question("echo hi", Vec::new())).allowed(Turn::ends(&ran));
    Turn::thinks("Let me look.")
        .then(Turn::sends(AgentEvent::RequestStart {
            n: 1,
            model: "alpha".to_string(),
            sent: Arc::new(agent::sent::RequestSent::of_system("You are lulu.")),
        }))
        .then(Turn::says("Looking."))
        .then(Turn::sends(AgentEvent::Nudged {
            kind: agent::NudgeKind::EmptyReply,
            text: Some("Your last reply was empty.".to_string()),
            calls: Vec::new(),
        }))
        .then(Turn::sends(AgentEvent::Shed {
            n: 1,
            results: 1,
            tokens: 900,
            calls: vec!["Read a.rs".to_string()],
        }))
        .then(Turn::starts(&read))
        .then(Turn::sends(AgentEvent::ToolArgsRewritten {
            call_id: "call_r".to_string(),
            label: agent::capabilities_core::tool_label("read", &rewritten),
            args: rewritten,
        }))
        .then(Turn::ends(&read))
        .then(Turn::sends(AgentEvent::Compacting))
        .then(Turn::sends(AgentEvent::Compacted {
            before: 40,
            after: 6,
            in_turn: true,
            summary: None,
        }))
        .then(Turn::sends(AgentEvent::PromptCut {
            expected: 9_000,
            reported: 4_000,
        }))
        .then(Turn::sends(AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        }))
        .then(Turn::sends(AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        }))
        .then(Turn::says("A draft."))
        .then(Turn::sends(AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported claim".to_string(),
            draft_solid_bytes: None,
        }))
        .then(Turn::says("Again and again and again."))
        .then(Turn::sends(AgentEvent::RepeatCut {
            dropped: 2,
            bytes: 10,
        }))
        .then(Turn::starts(&echo_hi()))
        .then(Turn::asks(ask))
        .then(Turn::sends(AgentEvent::RequestEnd {
            n: 1,
            ending: agent::RequestEnding::Answered,
            usage: agent::model::Usage::default(),
            cache_reported: true,
            usage_reported: true,
            first_token_ms: Some(5),
            stop: None,
            broke: None,
            watch: None,
        }))
        .then(Turn::says("I will finish it next."))
        .then(Turn::incomplete(agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: String::new(),
            recovery_spent: false,
        }))
        .done()
}

/// One turn with one of each turn event, then a turn that fails: the whole
/// sequence of updates, in order, and how each prompt ends.
#[tokio::test]
async fn a_turn_of_every_event_sends_the_stated_updates() {
    let (stops, harness) = run(
        Script::new().on("every event", every_turn_event()).on(
            "fail",
            Turn::fails(AgentErrorSource::Run, "the server went away").idle(),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let mut stops = Vec::new();
            for text in ["every event", "fail"] {
                let response = cx
                    .send_request(PromptRequest::new(
                        session_id.clone(),
                        vec![ContentBlock::Text(TextContent::new(text))],
                    ))
                    .block_task()
                    .await?;
                stops.push(response.stop_reason);
            }
            Ok(stops)
        },
    )
    .await;
    assert_eq!(stops, [StopReason::EndTurn, StopReason::EndTurn]);
    let client = harness.client.lock().unwrap();
    assert_eq!(wire(&client), EVERY_EVENT);
}

/// How a prompt ended: its stop reason, or the JSON-RPC error it was
/// answered with, its code, its message and its data (the reason, as JSON).
fn ended(result: Result<StopReason>) -> String {
    match result {
        Ok(stop) => format!("{stop:?}"),
        Err(error) => format!(
            "error {} {:?} {}",
            i32::from(error.code),
            error.message,
            error
                .data
                .as_ref()
                .map_or_else(|| "-".to_string(), ToString::to_string)
        ),
    }
}

/// Send `text` as a prompt and say how it ended ([`ended`]).
async fn prompt_ended(cx: &ConnectionTo<Agent>, session_id: &SessionId, text: &str) -> String {
    let result = cx
        .send_request(PromptRequest::new(
            session_id.clone(),
            vec![ContentBlock::Text(TextContent::new(text))],
        ))
        .block_task()
        .await
        .map(|response| response.stop_reason);
    ended(result)
}

/// The agent goes away: at the top of the relay's loop (the first prompt),
/// and before a prompt can take its room on the agent's queue (the second).
/// Both answer with the text that says so, and `end_turn`.
#[tokio::test]
async fn an_agent_gone_before_and_in_a_turn_ends_it_with_its_text() {
    let (endings, harness) = run(
        Script::new().on("go away", Turn::says("Starting.").then(Turn::dies())),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let first = prompt_ended(&cx, &session_id, "go away").await;
            let second = prompt_ended(&cx, &session_id, "anyone there").await;
            Ok((first, second))
        },
    )
    .await;
    assert_eq!(endings, ("EndTurn".to_string(), "EndTurn".to_string()));
    let client = harness.client.lock().unwrap();
    assert_eq!(wire(&client), GONE_BEFORE_AND_IN);
}

/// The agent goes away as its question comes (the editor answers late, and
/// whether its request was sent before the relay saw the agent gone is a
/// race), or as the editor's answer is sent to it (it stopped reading its
/// ops). Both end as the two above do: the call settles as stopped, so the
/// editor shows none running, then the text that says the agent is gone,
/// and `end_turn`.
#[tokio::test]
async fn an_agent_gone_around_a_permission_ends_it_with_its_text() {
    for (decision, then, stated) in [
        ("allow_late", Turn::dies(), GONE_WHILE_ASKED),
        (
            "allow",
            Turn::deafens().then(Turn::holds(Duration::from_secs(30))),
            GONE_AS_ANSWERED,
        ),
    ] {
        let (ending, harness) = run(
            Script::new().on(
                "run echo hi",
                Turn::starts(&echo_hi())
                    .then(Turn::sends(bash_question("echo hi", Vec::new())))
                    .then(then),
            ),
            decision,
            Some("openai:alpha"),
            async |cx, harness| {
                let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
                Ok(prompt_ended(&cx, &session_id, "run echo hi").await)
            },
        )
        .await;
        let client = harness.client.lock().unwrap();
        if decision == "allow" {
            assert_eq!(client.permission_requests.len(), 1, "the editor answered");
        }
        assert_eq!(format!("{ending}\n{}", wire(&client)), stated, "{decision}");
    }
}

/// A permission request answered each way: allowed once, allowed for the
/// session, denied (the turn ends `cancelled`), cancelled by
/// `session/cancel` while it is open, and answered with an error by the
/// editor. What the prompt answers, what the agent was told, and the
/// updates in order.
#[tokio::test]
async fn a_permission_answered_five_ways_ends_as_stated() {
    for (decision, cancel, stated) in [
        ("allow", false, ALLOWED_ONCE),
        ("allow_session", false, ALLOWED_FOR_SESSION),
        ("reject", false, DENIED),
        ("allow_late", true, CANCELLED_WHILE_ASKED),
        ("error", false, EDITOR_FAILED),
    ] {
        let (ending, harness) = run(
            Script::new().on("run echo hi", approval_turn()),
            decision,
            Some("openai:alpha"),
            async move |cx, harness| {
                let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
                let prompt = cx.send_request(PromptRequest::new(
                    session_id.clone(),
                    vec![ContentBlock::Text(TextContent::new("run echo hi"))],
                ));
                if cancel {
                    // The request is open: the editor holds its answer.
                    while harness
                        .client
                        .lock()
                        .unwrap()
                        .permission_requests
                        .is_empty()
                    {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    cx.send_notification(CancelNotification::new(session_id))?;
                }
                let result = prompt.block_task().await;
                Ok(ended(result.map(|response| response.stop_reason)))
            },
        )
        .await;
        let seen = harness.seen.lock().unwrap();
        let client = harness.client.lock().unwrap();
        assert_eq!(
            format!(
                "{ending}\napprovals {:?} cancels {}\n{}",
                seen.approvals,
                seen.cancels,
                wire(&client)
            ),
            stated,
            "{decision}"
        );
    }
}

const EVERY_EVENT: &str = r#"{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Let me look."},"messageId":"lulu-message-1"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking."},"messageId":"lulu-message-2"}
{"sessionUpdate":"tool_call","toolCallId":"call_r","title":"Read a.rs","kind":"read","status":"in_progress","rawInput":{"path":"a.rs"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_r","title":"Read b.rs","rawInput":{"path":"b.rs"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_r","status":"completed","title":"Read b.rs · _ms","content":[{"type":"content","content":{"type":"text","text":"{\"code\":\"ok\",\"data\":{\"content\":\"one\\n\"}}"}}],"rawOutput":{"code":"ok","data":{"content":"one\n"}}}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"→ Compacting the conversation to make room"},"messageId":"lulu-message-3"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"→ Compacted 40 messages → 6"},"messageId":"lulu-message-4"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"→ The server read 4k of 9k tokens and dropped the rest; old tool output was shed to fit"},"messageId":"lulu-message-5"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn"},"messageId":"lulu-message-6"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking"},"messageId":"lulu-message-7"}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"\n↻ grounding rejected this draft: unsupported claim\n\nA draft.\n"},"messageId":"lulu-message-8"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Again and again "},"messageId":"lulu-message-9"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"→ The reply began to repeat itself; it was stopped and about 2 tokens of the loop dropped"},"messageId":"lulu-message-10"}
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"in_progress"}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"completed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"exit=0: hi"}}],"rawOutput":{"summary":"exit=0: hi"}}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"I will finish it next."},"messageId":"lulu-message-11"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"▲ Stopped before finishing\nIt said it would act but made no tool call.\nsend a message to resume · /retry start over · /model try another model"},"messageId":"lulu-message-12"}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"2 steps · _ms · 1 in · 1 out"},"messageId":"lulu-message-13"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ The turn failed\nThe server went away.\n/retry try again · /model change provider"},"messageId":"lulu-message-14"}
"#;

const GONE_BEFORE_AND_IN: &str = r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ The agent stopped unexpectedly\nRestart the agent from your editor."},"messageId":"lulu-message-1"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ The agent stopped unexpectedly\nRestart the agent from your editor."},"messageId":"lulu-message-2"}
"#;

const GONE_WHILE_ASKED: &str = r#"EndTurn
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"failed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"Stopped before it finished"}}]}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ The agent stopped unexpectedly\nRestart the agent from your editor."},"messageId":"lulu-message-1"}
"#;

const GONE_AS_ANSWERED: &str = r#"EndTurn
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"failed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"Stopped before it finished"}}]}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"✗ The agent stopped unexpectedly\nRestart the agent from your editor."},"messageId":"lulu-message-1"}
"#;

const ALLOWED_ONCE: &str = r#"EndTurn
approvals [AllowOnce] cancels 0
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Let me run it."},"messageId":"lulu-message-1"}
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"in_progress"}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"completed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"exit=0: hi"}}],"rawOutput":{"summary":"exit=0: hi"}}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"\n↻ grounding rejected this draft: say what it printed\n\nIt printed something.\n"},"messageId":"lulu-message-2"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The command printed hi."},"messageId":"lulu-message-3"}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"1 step · _ms · 1 in · 1 out"},"messageId":"lulu-message-4"}
"#;

const ALLOWED_FOR_SESSION: &str = r#"EndTurn
approvals [AllowForSession] cancels 0
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Let me run it."},"messageId":"lulu-message-1"}
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"in_progress"}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"completed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"exit=0: hi"}}],"rawOutput":{"summary":"exit=0: hi"}}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"\n↻ grounding rejected this draft: say what it printed\n\nIt printed something.\n"},"messageId":"lulu-message-2"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The command printed hi."},"messageId":"lulu-message-3"}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"1 step · _ms · 1 in · 1 out"},"messageId":"lulu-message-4"}
"#;

const DENIED: &str = r#"Cancelled
approvals [Deny] cancels 0
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Let me run it."},"messageId":"lulu-message-1"}
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"failed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"Denied by you"}}]}
"#;

const CANCELLED_WHILE_ASKED: &str = r#"EndTurn
approvals [Deny] cancels 0
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Let me run it."},"messageId":"lulu-message-1"}
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"in_progress"}
{"sessionUpdate":"tool_call_update","toolCallId":"call_1","status":"failed","title":"Run echo hi · _ms","content":[{"type":"content","content":{"type":"text","text":"denied"}}],"rawOutput":{"code":"error","error":"denied"}}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"\n↻ grounding rejected this draft: say what it printed\n\nIt printed something.\n"},"messageId":"lulu-message-2"}
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The command printed hi."},"messageId":"lulu-message-3"}
{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"1 step · _ms · 1 in · 1 out"},"messageId":"lulu-message-4"}
"#;

const EDITOR_FAILED: &str = r#"error -32603 "Internal error" "the editor failed"
approvals [Deny] cancels 0
{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Let me run it."},"messageId":"lulu-message-1"}
{"sessionUpdate":"tool_call","toolCallId":"call_1","title":"Run echo hi","kind":"execute","status":"in_progress","rawInput":{"command":"echo hi"}}
"#;
