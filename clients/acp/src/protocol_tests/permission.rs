//! The client's permission answer, the options it offers, and a call a gate rewrote.

use super::*;

#[tokio::test]
async fn a_new_session_carries_a_persistent_id_and_the_pickers() {
    let (session, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((session_id, response))
        },
    )
    .await;
    let (session_id, response) = session;
    assert_eq!(
        session_id.0.as_ref(),
        RESERVED_ID,
        "the id the agent will save under"
    );
    let ids: Vec<String> = response
        .config_options
        .unwrap_or_default()
        .iter()
        .map(|option| option.id.0.to_string())
        .collect();
    assert_eq!(ids, ["mode", "model", "effort", "profile"]);
    assert!(response.modes.is_some());
    drop(harness);
}

#[tokio::test]
async fn the_clients_permission_answer_reaches_the_waiting_request() {
    for (decision, allowed, status) in [
        ("allow", ApprovalAnswer::AllowOnce, "completed"),
        (
            "allow_session",
            ApprovalAnswer::AllowForSession,
            "completed",
        ),
    ] {
        let (stop, harness) = answered(decision).await;
        assert_eq!(stop, StopReason::EndTurn, "{decision}");
        let seen = harness.seen.lock().unwrap();
        assert_eq!(
            seen.approvals,
            [allowed],
            "{decision}: the agent got the client's decision"
        );
        assert_eq!(seen.stops_after_deny, 0, "{decision}: an allow runs on");
        let client = harness.client.lock().unwrap();
        assert_eq!(client.permission_requests.len(), 1, "{decision}");
        assert_eq!(
            permission_options(&client.permission_requests[0]),
            card_choices(),
            "{decision}"
        );
        let kinds = update_kinds(&client.updates);
        assert!(
            kinds.contains(&"call") && kinds.contains(&"call_update") && kinds.contains(&"agent"),
            "{decision}: {kinds:?}"
        );
        // The call reads as the TUI's step row does: its verb and target,
        // never the tool's id; so does the permission request.
        let titles: Vec<&str> = client
            .updates
            .iter()
            .filter_map(|session_update| match session_update {
                SessionUpdate::ToolCall(call) => Some(call.title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Run echo hi"], "{decision}");
        // Announced by its start, run on the answer (the request marked it
        // pending between the two), then done: one entry, in order.
        assert_eq!(
            call_statuses(&client.updates, "call_1"),
            [json!("in_progress"), json!("in_progress"), json!(status)],
            "{decision}"
        );
        assert_eq!(
            client.permission_requests[0]
                .tool_call
                .fields
                .title
                .as_deref(),
            Some("Run echo hi"),
            "{decision}"
        );
        assert_the_text_reads_as_the_tuis(decision, &client);
        let last_status =
            client
                .updates
                .iter()
                .rev()
                .find_map(|session_update| match session_update {
                    SessionUpdate::ToolCallUpdate(update) => update.fields.status,
                    _ => None,
                });
        assert_eq!(
            serde_json::to_value(last_status).unwrap(),
            json!(status),
            "{decision}"
        );
    }
}

/// "run echo hi" in a new thread, the client answering `decision`: how the
/// prompt ended, and what both sides saw.
async fn answered(decision: &'static str) -> (StopReason, Harness) {
    run(
        Script::new().on("run echo hi", approval_turn()),
        decision,
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new(
                        "run echo hi".to_string(),
                    ))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await
}

/// The turn's text reads as the TUI's does: each segment arrives whole, the
/// rejected draft is a thought, and the footer follows the answer.
fn assert_the_text_reads_as_the_tuis(decision: &str, client: &ClientSide) {
    let kinds = update_kinds(&client.updates);
    let text_of = |chunk: &ContentChunk| match &chunk.content {
        ContentBlock::Text(text) => Some(text.text.clone()),
        _ => None,
    };
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => text_of(chunk),
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        ["Let me run it.", "The command printed hi."],
        "{decision}: each segment arrives whole, and the draft is not a message"
    );
    let first = |kind: &str| kinds.iter().position(|found| *found == kind);
    assert!(
        first("agent") < first("call"),
        "{decision}: the text before the call precedes it: {kinds:?}"
    );
    let thoughts: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => text_of(chunk),
            _ => None,
        })
        .collect();
    assert_eq!(
        thoughts[0],
        "\n↻ grounding rejected this draft: say what it printed\n\nIt printed something.\n",
        "{decision}: the rejected draft reaches the editor as a thought"
    );
    // The turn footer is the turn's last thought (§9.8), after the
    // answer, and says the turn's one step first, as the TUI's does:
    // `1 step · <time> · 1 in · 1 out`.
    assert_eq!(thoughts.len(), 2, "{decision}: {thoughts:?}");
    assert!(
        thoughts[1].starts_with("1 step · ") && thoughts[1].ends_with(" · 1 in · 1 out"),
        "{decision}: {thoughts:?}"
    );
    let footer = kinds.iter().rposition(|kind| *kind == "thought");
    let answer = kinds.iter().rposition(|kind| *kind == "agent");
    assert!(
        answer < footer,
        "{decision}: the footer follows the answer: {kinds:?}"
    );
}

/// The options a permission request offers: id, label, kind.
fn permission_options(
    request: &RequestPermissionRequest,
) -> Vec<(String, String, serde_json::Value)> {
    request
        .options
        .iter()
        .map(|option| {
            (
                option.option_id.0.to_string(),
                option.name.clone(),
                serde_json::to_value(option.kind).unwrap(),
            )
        })
        .collect()
}

/// The question card's three choices (§9.11), in its words: once, this
/// session (the rule the request named), or deny and say why.
fn card_choices() -> Vec<(String, String, serde_json::Value)> {
    vec![
        ("allow".into(), "Allow once".into(), json!("allow_once")),
        (
            "allow_session".into(),
            "Allow echo hi for this session".into(),
            json!("allow_always"),
        ),
        (
            "reject".into(),
            "Deny, and tell Lulu why".into(),
            json!("reject_once"),
        ),
    ]
}

/// A gated call reaches the editor in the order the agent sends it: its start
/// announces it (`in_progress`), the permission request marks it `pending`,
/// and the answer settles it, `in_progress` on an allow (then its end) and
/// `failed` on a deny.
#[tokio::test]
async fn a_gated_call_starts_then_is_asked_about_then_settles() {
    for (decision, settled) in [
        ("allow", vec![json!("in_progress"), json!("completed")]),
        ("reject", vec![json!("failed")]),
    ] {
        let (_, harness) = answered(decision).await;
        let client = harness.client.lock().unwrap();
        assert_eq!(client.permission_requests.len(), 1, "{decision}");
        let (before, after) = client.updates.split_at(client.asked_after[0]);
        assert_eq!(
            call_statuses(before, "call_1"),
            [json!("in_progress")],
            "{decision}: announced by its start"
        );
        let asked = &client.permission_requests[0].tool_call;
        assert_eq!(asked.tool_call_id.0.as_ref(), "call_1", "{decision}");
        assert_eq!(
            serde_json::to_value(asked.fields.status).unwrap(),
            json!("pending"),
            "{decision}: the request marks it pending"
        );
        assert_eq!(
            call_statuses(after, "call_1"),
            settled,
            "{decision}: the answer settles it"
        );
    }
}

/// A reject is the card's `Deny, and tell Lulu why`: the agent gets the
/// deny, then a stop, and the prompt ends cancelled with no answer, so the
/// user says why next. That next prompt runs a turn of its own.
#[tokio::test]
async fn a_reject_denies_the_call_and_stops_the_turn() {
    let ((first, next), harness) = run(
        Script::new().on("run echo hi", approval_turn()),
        "reject",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let first = cx
                .send_request(PromptRequest::new(
                    session_id.clone(),
                    vec![ContentBlock::Text(TextContent::new("run echo hi"))],
                ))
                .block_task()
                .await?;
            let next = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new("/retry"))],
                ))
                .block_task()
                .await?;
            Ok((first.stop_reason, next.stop_reason))
        },
    )
    .await;
    assert_eq!(first, StopReason::Cancelled);
    assert_eq!(next, StopReason::EndTurn);
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.approvals, [ApprovalAnswer::Deny]);
    assert_eq!(seen.stops_after_deny, 1, "the deny is followed by a stop");
    assert_eq!(seen.retries.len(), 1);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        permission_options(&client.permission_requests[0]),
        card_choices()
    );
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        ["Let me run it.", "Answered on the retry."],
        "the stopped turn sends no answer, and the next prompt gets its own"
    );
    // The denied call is announced by its start, and the answer settles
    // it, so the editor's entry does not stay pending.
    assert_eq!(
        call_statuses(&client.updates, "call_1"),
        [json!("in_progress"), json!("failed")]
    );
    let denied = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_1"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_DENIED)))
    });
    assert!(denied, "the deny says why, as the TUI's step does");
}

/// A call no session rule covers (a compound command) is offered once or
/// no, never "for this session", as in the TUI.
#[tokio::test]
async fn a_call_no_rule_covers_offers_no_session_option() {
    let ask = Ask::new(bash_question("echo hi && echo there", Vec::new()));
    let turn = approval_turn_with(Turn::starts(&echo_hi()), ask);
    let ((), harness) = run(
        Script::new().on("run two commands", turn),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new("run two commands"))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ids: Vec<String> = client.permission_requests[0]
        .options
        .iter()
        .map(|option| option.option_id.0.to_string())
        .collect();
    assert_eq!(ids, ["allow", "reject"]);
    assert_eq!(
        harness.seen.lock().unwrap().approvals,
        [ApprovalAnswer::AllowOnce]
    );
}

/// A call the gate judged risky reaches the editor with a line under it for
/// each finding, as the TUI's card words them, and offers no session option.
#[tokio::test]
async fn a_risky_call_shows_its_findings_to_the_editor() {
    let finding = agent::model::RiskFinding {
        rule: "delete".to_string(),
        reason: "deletes your home directory".to_string(),
        target: Some("~".to_string()),
        instead: None,
    };
    let ask = Ask::new(bash_question("rm -rf ~", vec![finding]));
    let turn = approval_turn_with(Turn::starts(&echo_hi()), ask);
    let ((), harness) = run(
        Script::new().on("run a risky command", turn),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new("run a risky command"))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let request = &client.permission_requests[0];
    let ids: Vec<String> = request
        .options
        .iter()
        .map(|option| option.option_id.0.to_string())
        .collect();
    assert_eq!(ids, ["allow", "reject"]);
    let content = serde_json::to_value(&request.tool_call.fields.content).unwrap();
    assert_eq!(
        content,
        json!([{
            "type": "content",
            "content": {"type": "text", "text": "deletes your home directory · ~"}
        }])
    );
}

/// A call a gate rewrites before the person is asked: the model's arguments,
/// then the question ahead of the rewrite (the order a frontend must read as
/// well as the agent's own, since the question carries the arguments that
/// run), then the rewrite, then the end.
fn rewrite_then_ask() -> Turn {
    let model_call = Call::new("read", json!({ "path": "a.txt" }), "call_rw");
    let run_call = Call::new("read", json!({ "path": "docs/b.txt" }), "call_rw");
    let rewritten = AgentEvent::ToolArgsRewritten {
        call_id: "call_rw".to_string(),
        label: agent::capabilities_core::tool_label("read", &json!({ "path": "docs/b.txt" })),
        args: json!({ "path": "docs/b.txt" }),
    };
    let ask = Ask::new(run_call.request(5)).behind(rewritten);
    let ask = ask
        .allowed(Turn::ends(&run_call))
        .denied(Turn::ends(&run_call));
    Turn::starts(&model_call).then(Turn::asks(ask)).done()
}

/// A gate that rewrites a call's arguments reaches the editor: the question
/// about the call, read before the rewrite, names what would run, and
/// the rewrite is a `tool_call_update` with the new title and the raw input
/// that run, before the call ends.
#[tokio::test]
async fn a_rewritten_call_is_updated_in_the_editor_with_its_new_title_and_input() {
    let script = Script::new().on("a gate rewrites the call", rewrite_then_ask());
    let ((), harness) = run(
        script,
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "a gate rewrites the call").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let started = client.updates.iter().find_map(|update| match update {
        SessionUpdate::ToolCall(call) if call.tool_call_id.0.as_ref() == "call_rw" => Some(call),
        _ => None,
    });
    let started = started.expect("the call was announced");
    assert!(started.title.contains("a.txt"), "{}", started.title);
    assert_eq!(
        started.raw_input,
        Some(json!({ "path": "a.txt" })),
        "the editor was first told the model's arguments"
    );
    let updates: Vec<(String, ToolCallUpdateFields)> = call_ends(&client)
        .into_iter()
        .filter(|(id, _)| id == "call_rw")
        .collect();
    let request = client.permission_requests.first().expect("the question");
    let asked = request
        .tool_call
        .fields
        .title
        .as_deref()
        .unwrap_or_default();
    assert!(
        asked.contains("docs/b.txt"),
        "the question is never stale: {asked}"
    );
    assert_eq!(
        request.tool_call.fields.raw_input,
        Some(json!({ "path": "docs/b.txt" }))
    );
    let renamed_at = updates
        .iter()
        .position(|(_, fields)| fields.raw_input.is_some())
        .expect("the rewrite is an update");
    let (_, renamed) = &updates[renamed_at];
    assert!(
        renamed
            .title
            .as_deref()
            .is_some_and(|title| title.contains("docs/b.txt")),
        "{:?}",
        renamed.title
    );
    assert_eq!(renamed.raw_input, Some(json!({ "path": "docs/b.txt" })));
    assert!(
        renamed.status.is_none(),
        "a rename does not end the call: {:?}",
        renamed.status
    );
    assert!(
        updates[renamed_at + 1..]
            .iter()
            .any(|(_, fields)| fields.status.is_some()),
        "the end of the call is a later update than the rename"
    );
}
