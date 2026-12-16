//! A compaction inside the turn, and an agent that goes away.

use super::*;

/// The answer, then the history compacted inside the turn, as the real
/// agent's auto-compaction does: after the totals, before idle.
fn answered_then_compacted() -> Turn {
    let answered = Turn::says("Answered.").then(Turn::sends(AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    }));
    let compacted = AgentEvent::Compacted {
        before: 42,
        after: 6,
        in_turn: false,
        summary: None,
    };
    answered.then(Turn::sends(compacted)).idle()
}

/// The saved conversation compacted inside the turn before it answers, as a
/// turn too large to send does.
fn compacted_then_answered() -> Turn {
    let compacted = AgentEvent::Compacted {
        before: 30,
        after: 2,
        in_turn: true,
        summary: None,
    };
    let compacting = Turn::sends(AgentEvent::Compacting).then(Turn::sends(compacted));
    compacting.then(Turn::says("Answered.")).done()
}

/// A compaction inside a turn reaches the editor as the TUI's notice
/// (§9.9), after the answer; a `/compact` between turns says it in its own
/// reply, and its event never opens the next prompt.
#[tokio::test]
async fn a_compaction_in_the_turn_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run(
        Script::new().on("answer, then compact", answered_then_compacted()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id.clone(),
                vec![ContentBlock::Text(TextContent::new("/compact"))],
            ))
            .block_task()
            .await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new("answer, then compact"))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    assert_eq!(harness.seen.lock().unwrap().slashes, ["compact"]);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["compact done", "Answered.", "→ Compacted 42 messages → 6"]
    );
}

/// A compaction inside the turn, before its answer, reaches the editor as
/// the same notice as one after it; a `/compact` before the turn still does
/// not (its reply said it).
#[tokio::test]
async fn a_compaction_inside_the_turn_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run(
        Script::new().on("compact, then answer", compacted_then_answered()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new("compact, then answer"))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["→ Compacted 30 messages → 2", "Answered."]
    );
    // The notice while it runs is a thought, and the result follows it.
    let at = |wanted: &dyn Fn(&SessionUpdate) -> bool| client.updates.iter().position(wanted);
    let compacting = at(&|update| {
        matches!(update, SessionUpdate::AgentThoughtChunk(chunk)
            if matches!(&chunk.content, ContentBlock::Text(text)
                if text.text == agent::present::notice(agent::present::COMPACTING)))
    })
    .expect("the notice, as a thought");
    let compacted = at(&|update| {
        matches!(update, SessionUpdate::AgentMessageChunk(chunk)
            if matches!(&chunk.content, ContentBlock::Text(text)
                if text.text.contains("Compacted 30 messages")))
    })
    .expect("the result");
    assert!(compacting < compacted, "the notice first");
}

/// The agent gone mid-prompt is the TUI's `✗ The agent stopped
/// unexpectedly` (§9.10) with ACP's own cause, not a protocol error.
#[tokio::test]
async fn a_gone_agent_reads_as_its_problem() {
    let (stop, harness) = run(
        Script::new().on("stop the agent", Turn::dies()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new("stop the agent"))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        ["✗ The agent stopped unexpectedly\nRestart the agent from your editor."]
    );
}

/// The agent gone with answer text held back (a draft its gate has not
/// judged) sends none of it, nor the thought behind it: only the problem.
/// The calls it stopped are settled; nothing else the turn held is said.
#[tokio::test]
async fn a_gone_agent_sends_nothing_it_held_back() {
    let ((), harness) = run(
        Script::new().on(
            "stop the agent with text held",
            Turn::says("A draft the gate may still reject.")
                .then(Turn::thinks("held behind the text"))
                .then(Turn::dies()),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let _ = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new(
                        "stop the agent with text held",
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
        agent_messages(&client),
        ["✗ The agent stopped unexpectedly\nRestart the agent from your editor."]
    );
    assert!(
        thought_texts(&client.updates).is_empty(),
        "{:?}",
        thought_texts(&client.updates)
    );
}
