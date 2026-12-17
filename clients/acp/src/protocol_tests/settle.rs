//! How a call left running is settled, and how long its title says it ran.

use super::*;

/// A turn that goes idle before `Done` with a call still running settles the
/// call as stopped: it never reads as completed with an empty result.
#[tokio::test]
async fn an_idle_turn_settles_the_call_still_running_as_stopped() {
    let harness = prompted(
        "go idle with a call running",
        Turn::starts(&Call::bash("sleep 60", "call_idle")).idle(),
        "allow",
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_idle"),
        [json!("in_progress"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_idle"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// The same when the idle turn ends a permission wait: the call the request
/// announced settles as stopped, not as a call that completed.
#[tokio::test]
async fn an_idle_turn_ending_a_permission_wait_settles_the_asked_call() {
    let harness = prompted(
        "go idle while asking",
        Turn::sends(Call::bash("sleep 60", "call_ask").request(77)).idle(),
        "allow_late",
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_ask"),
        [json!("pending"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_ask"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// The same when the agent goes away while it asks about a call that only
/// its request announced: that call settles as stopped too.
#[tokio::test]
async fn an_agent_gone_while_asking_settles_the_announced_call() {
    let harness = prompted(
        "go away while asking",
        Turn::sends(Call::bash("sleep 60", "call_ask").request(77)).then(Turn::dies()),
        "allow_late",
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_ask"),
        [json!("pending"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_ask"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// A turn that stops with a call still running settles it in the editor,
/// in the TUI's words, so no call stays in progress after the turn.
#[tokio::test]
async fn a_stop_settles_the_call_still_running() {
    let (stop, harness) = run(
        Script::new().on(
            "stop while it runs",
            Turn::starts(&Call::bash("sleep 60", "call_9")).then(Turn::stopped()),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new("stop while it runs"))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await;
    assert_eq!(stop, StopReason::Cancelled);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_9"),
        [json!("in_progress"), json!("failed")]
    );
    let stopped = client.updates.iter().any(|update| {
        matches!(update, SessionUpdate::ToolCallUpdate(update)
            if update.tool_call_id.0.as_ref() == "call_9"
                && serde_json::to_string(&update.fields)
                    .is_ok_and(|fields| fields.contains(agent::present::STEP_STOPPED)))
    });
    assert!(stopped, "the stop says why: {:?}", client.updates);
}

/// The milliseconds a settled call's title (`Run echo hi · 3ms`) reports.
fn title_ms(client: &ClientSide, call_id: &str) -> u128 {
    let ends = call_ends(client);
    let (_, fields) = ends
        .iter()
        .rfind(|(id, _)| id == call_id)
        .expect("the call ended");
    let title = fields.title.as_deref().expect("a title");
    title
        .rsplit(" · ")
        .next()
        .and_then(|time| time.strip_suffix("ms"))
        .and_then(|time| time.parse().ok())
        .unwrap_or_else(|| panic!("a time in ms: {title}"))
}

/// Run one `prompt`, answered with `turn`, as the editor, answering
/// permission requests with `decision`.
async fn prompted(prompt: &'static str, turn: Turn, decision: &'static str) -> Harness {
    let ((), harness) = run(
        Script::new().on(prompt, turn),
        decision,
        Some("openai:alpha"),
        async move |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new(prompt))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    harness
}

/// How long the call of [`slow_approval`] waits between its request and its
/// start.
const SLOW_APPROVAL_WAIT: Duration = Duration::from_millis(400);

/// A call announced by its permission request whose start follows
/// [`SLOW_APPROVAL_WAIT`] later; it ends at once.
fn slow_approval() -> Turn {
    let call = Call::bash("echo hi", "call_slow").returning(r#"{"summary":"exit=0: hi"}"#);
    let asked = Turn::sends(call.request(7)).then(Turn::holds(SLOW_APPROVAL_WAIT));
    asked.then(Turn::calls(&call)).done()
}

/// A call announced by its permission request counts its time from when its
/// `ToolStart` arrives, as the TUI's does, not from the request: a start that
/// comes [`SLOW_APPROVAL_WAIT`] after the request leaves that wait out.
#[tokio::test]
async fn a_calls_time_counts_from_its_start_not_from_its_request() {
    let prompt = "ask, then start late";
    let harness = prompted(prompt, slow_approval(), "allow").await;
    let client = harness.client.lock().unwrap();
    let ms = title_ms(&client, "call_slow");
    assert!(
        ms < SLOW_APPROVAL_WAIT.as_millis() / 2,
        "counted from the start, not the request: {ms}ms"
    );
}

/// The run sends a call's start before the gate asks, so the call's time
/// includes the wait for the answer, as the TUI's does. A start that comes
/// after the request (no model call sends that order now, but a frontend reads
/// it) is held until the answer with the instant it arrived, so its time
/// includes the rest of the wait too.
#[tokio::test]
async fn the_wait_for_the_answer_is_part_of_the_calls_time() {
    let ask = Ask::new(bash_question("echo hi", Vec::new())).behind(echo_hi().start());
    let asked_first = approval_turn_with(Turn::default(), ask);
    for (prompt, turn) in [
        ("run echo hi", approval_turn()),
        ("ask, then start", asked_first),
    ] {
        let harness = prompted(prompt, turn, "allow_late").await;
        let client = harness.client.lock().unwrap();
        let ms = title_ms(&client, "call_1");
        assert!(
            ms >= LATE_ANSWER_WAIT.as_millis() * 3 / 4,
            "{prompt}: the wait is part of the call's time: {ms}ms"
        );
    }
}

/// How the turn of [`lost_end`] ends when it ends incomplete.
fn lost_end_ending() -> agent::TurnIncomplete {
    agent::TurnIncomplete {
        reason: agent::IncompleteReason::Stalled,
        promised: "Let me read the rest:".to_string(),
        recovery_spent: false,
    }
}

/// A call that starts and never ends, then the turn finishes, or stops
/// before finishing when `incomplete`.
fn lost_end(incomplete: bool) -> Turn {
    let started = Turn::starts(&Call::bash("sleep 60", "call_lost"));
    let ending = if incomplete {
        Turn::incomplete(lost_end_ending())
    } else {
        Turn::default()
    };
    started.then(ending).done()
}

/// A turn that finishes, or ends incomplete, with a call that never reported
/// a result settles it in the editor, as the TUI's step does: failed, saying
/// why, ahead of the problem (an incomplete turn) or the footer (a finished
/// one).
#[tokio::test]
async fn a_turn_that_ends_settles_the_call_that_lost_its_end() {
    for (prompt, incomplete) in [
        ("finish with a call running", false),
        ("stall with a call running", true),
    ] {
        let harness = prompted(prompt, lost_end(incomplete), "allow").await;
        let client = harness.client.lock().unwrap();
        assert_eq!(
            call_statuses(&client.updates, "call_lost"),
            [json!("in_progress"), json!("failed")],
            "{prompt}"
        );
        let settled = client.updates.iter().position(|update| {
            matches!(update, SessionUpdate::ToolCallUpdate(update)
                if update.tool_call_id.0.as_ref() == "call_lost"
                    && serde_json::to_string(&update.fields)
                        .is_ok_and(|fields| fields.contains(agent::present::STEP_NO_RESULT)))
        });
        let settled =
            settled.unwrap_or_else(|| panic!("{prompt}: it says why: {:?}", client.updates));
        let after = if incomplete {
            // The problem the turn ends on.
            let ending = lost_end_ending();
            let problem =
                agent::present::TurnProblem::incomplete(&ending).text(&ending.detail(), true);
            client.updates.iter().position(|update| match update {
                SessionUpdate::AgentMessageChunk(chunk) => {
                    matches!(&chunk.content, ContentBlock::Text(text) if text.text == problem)
                }
                _ => false,
            })
        } else {
            // The footer, the turn's last thought.
            client
                .updates
                .iter()
                .rposition(|update| matches!(update, SessionUpdate::AgentThoughtChunk(_)))
        };
        let after =
            after.unwrap_or_else(|| panic!("{prompt}: its last words: {:?}", client.updates));
        assert!(
            settled < after,
            "{prompt}: the step settles first: {:?}",
            update_kinds(&client.updates)
        );
    }
}

/// The agent gone with a call running settles the call, as a stop does:
/// nothing will end it, and the editor must not keep it in progress.
#[tokio::test]
async fn a_gone_agent_settles_the_call_still_running() {
    let ((), harness) = run(
        Script::new().on(
            "stop the agent mid call",
            Turn::starts(&Call::bash("sleep 60", "call_8")).then(Turn::dies()),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let _ = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new(
                        "stop the agent mid call",
                    ))],
                ))
                .block_task()
                .await;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        call_statuses(&client.updates, "call_8"),
        [json!("in_progress"), json!("failed")]
    );
}
