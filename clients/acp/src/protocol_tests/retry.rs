//! `/retry`, `/clear` and a deleted conversation: the thread keeps or moves its id.

use super::*;

/// `/retry` is advertised, and runs the thread's last question again as a
/// turn the editor sees like any other: never a slash command's text.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn retry_runs_the_threads_last_question_as_a_turn() {
    let (stop, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new("/retry".to_string()))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await;
    assert_eq!(stop, StopReason::EndTurn);
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.retries, [RESERVED_ID]);
    assert!(seen.chats.is_empty(), "{:?}", seen.chats);
    assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
    let client = harness.client.lock().unwrap();
    let messages: Vec<String> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(messages, ["Answered on the retry."]);
    let advertised = client.updates.iter().any(|u| match u {
        SessionUpdate::AvailableCommandsUpdate(update) => update
            .available_commands
            .iter()
            .any(|command| command.name == "retry"),
        _ => false,
    });
    assert!(advertised, "the editor's `/` menu offers /retry");
}

/// `/expand` belongs to the terminal UI (`CommandScope::Tui`): the editor's
/// `/` menu never offers it, though the agent lists it, and a prompt naming
/// it is not run as a command but goes to the model like any text.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_terminal_only_command_is_never_advertised() {
    let ((), harness) = run(
        Script::new().on("/expand", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new("/expand".to_string()))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert!(!seen.command_sessions.is_empty(), "the agent listed it");
    assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
    assert_eq!(seen.chats, ["/expand"]);
    let client = harness.client.lock().unwrap();
    let menus: Vec<Vec<String>> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::AvailableCommandsUpdate(update) => Some(
                update
                    .available_commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect(),
            ),
            _ => None,
        })
        .collect();
    assert!(!menus.is_empty(), "the editor got its `/` menu");
    for menu in &menus {
        assert!(menu.contains(&"clear".to_string()), "{menu:?}");
        assert!(!menu.contains(&"expand".to_string()), "{menu:?}");
    }
}

#[tokio::test]
async fn clear_keeps_the_threads_session_id() {
    let ((), harness) = run(
        Script::new().on("hello", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id.clone(),
                vec![ContentBlock::Text(TextContent::new("/clear".to_string()))],
            ))
            .block_task()
            .await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new("hello".to_string()))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.slashes, ["clear"]);
    assert_eq!(seen.slash_sessions, [RESERVED_ID]);
    assert_eq!(
        seen.chat_sessions,
        [RESERVED_ID],
        "the turn after /clear still names the thread's id"
    );
}

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn deleting_the_threads_conversation_moves_the_thread_to_a_new_one() {
    let ((), harness) = run(
        Script::new().on("hello", approval_turn()),
        "delete",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            harness
                .store
                .save_transcript(
                    RESERVED_ID,
                    &[Message::user("forget me")],
                    "openai:alpha",
                    &harness.dir.0.to_string_lossy(),
                )
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            cx.send_request(PromptRequest::new(
                session_id.clone(),
                vec![ContentBlock::Text(TextContent::new(format!(
                    "/session delete {RESERVED_ID}"
                )))],
            ))
            .block_task()
            .await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new("hello".to_string()))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    assert!(
        harness.store.load_transcript(RESERVED_ID).await.is_err(),
        "the deleted conversation stays deleted"
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(
        seen.resets,
        [RESERVED_ID],
        "the delete runs the deleted conversation's session boundary"
    );
    assert_eq!(seen.global_resets, 0, "no other thread is reset");
    assert_eq!(
        seen.chat_sessions,
        [NEXT_RESERVED_ID],
        "the next turn saves under a fresh id, not the deleted one"
    );
}
