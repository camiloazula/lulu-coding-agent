//! Held-back text, an incomplete turn's notice, message ids on chunks, and a mention.

use super::*;

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn text_held_back_before_a_run_error_still_reaches_the_editor() {
    let (stop, harness) = run(
        Script::new().on(
            "fail the run",
            Turn::says("Half an answer")
                .then(Turn::fails(AgentErrorSource::Run, "model unreachable"))
                .idle(),
        ),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    session_id,
                    vec![ContentBlock::Text(TextContent::new(
                        "fail the run".to_string(),
                    ))],
                ))
                .block_task()
                .await?;
            Ok(response.stop_reason)
        },
    )
    .await;
    assert_eq!(stop, StopReason::EndTurn);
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
    // The TUI's problem block (§9.10): glyph and title, the cause, the way
    // forward in commands.
    assert_eq!(
        messages,
        [
            "Half an answer",
            "✗ The turn failed\nModel unreachable.\n/retry try again · /model change provider"
        ]
    );
    let title = agent::present::TurnProblem::Failed.title();
    assert!(messages[1].starts_with(&format!("✗ {title}\n")));
}

/// An incomplete turn's narration reaches the editor as a thought, the one
/// message is the shared notice, and a reply cut off at the length limit
/// ends the prompt `max_tokens`.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn an_incomplete_turn_shows_the_notice_not_its_narration() {
    for (text, reason, recovery_spent) in [
        ("stall", agent::IncompleteReason::Stalled, false),
        (
            "run out of tokens",
            agent::IncompleteReason::MaxTokens,
            false,
        ),
        ("stall again", agent::IncompleteReason::Stalled, true),
    ] {
        // Narration, a thought behind it, then the turn stops before
        // finishing.
        let ending = agent::TurnIncomplete {
            reason,
            promised: "Let me read the rest:".to_string(),
            recovery_spent,
        };
        let narration = Turn::says("Let me read the rest:").then(Turn::thinks("hmm"));
        let turn = narration.then(Turn::incomplete(ending)).done();
        let (stop, harness) = run(
            Script::new().on(text, turn),
            "allow",
            Some("openai:alpha"),
            async |cx, harness| {
                let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
                let response = cx
                    .send_request(PromptRequest::new(
                        session_id,
                        vec![ContentBlock::Text(TextContent::new(text.to_string()))],
                    ))
                    .block_task()
                    .await?;
                Ok(response.stop_reason)
            },
        )
        .await;
        let expected = if reason == agent::IncompleteReason::MaxTokens {
            StopReason::MaxTokens
        } else {
            StopReason::EndTurn
        };
        assert_eq!(stop, expected, "{text}");
        let client = harness.client.lock().unwrap();
        let text_of = |block: &ContentBlock| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        };
        let messages: Vec<String> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentMessageChunk(chunk) => text_of(&chunk.content),
                _ => None,
            })
            .collect();
        // The TUI's problem block (§9.10): `▲` and the title, the cause,
        // then the way forward, which resumes only on a first stall.
        let ending = agent::TurnIncomplete {
            reason,
            promised: "Let me read the rest:".to_string(),
            recovery_spent,
        };
        let way = if recovery_spent {
            "/retry start over · /model try another model"
        } else {
            "send a message to resume · /retry start over · /model try another model"
        };
        assert_eq!(
            messages,
            [format!(
                "▲ {}\n{}\n{way}",
                ending.title(),
                agent::present::sentence(&ending.detail())
            )],
            "{text}: the problem is the only message"
        );
        assert_eq!(
            messages[0].starts_with("▲ Stopped again"),
            recovery_spent,
            "{text}: only the second strike gives up: {messages:?}"
        );
        let thoughts: Vec<String> = client
            .updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentThoughtChunk(chunk) => text_of(&chunk.content),
                _ => None,
            })
            .collect();
        assert_eq!(thoughts.len(), 3, "{text}: {thoughts:?}");
        assert_eq!(thoughts[0], "Let me read the rest:", "{text}");
        assert_eq!(thoughts[1], "hmm", "{text}: the thought held behind it");
        assert!(
            thoughts[2].ends_with(" · 1 in · 1 out"),
            "{text}: the footer"
        );
        let kinds = update_kinds(&client.updates);
        // The held thought follows its narration and comes before the
        // problem, not after it.
        let shown: Vec<_> = kinds
            .iter()
            .filter(|kind| matches!(**kind, "thought" | "agent"))
            .collect();
        assert_eq!(
            shown[..3],
            [&"thought", &"thought", &"agent"],
            "{text}: {kinds:?}"
        );
        let footer = kinds.iter().rposition(|kind| *kind == "thought");
        let problem = kinds.iter().rposition(|kind| *kind == "agent");
        assert!(
            problem < footer,
            "{text}: the footer follows the problem: {kinds:?}"
        );
    }
}

/// A turn that thinks in pieces, says what it will do, reads, thinks again
/// and answers: each message its chunks carry an id of.
fn messages() -> Turn {
    let read = Call::new("read", json!({ "path": "a.rs" }), "call_m")
        .returning(&json!({ "code": "ok", "summary": "FILE a.rs" }).to_string());
    Turn::thinks("Where ")
        .then(Turn::thinks("is it?"))
        .then(Turn::says("Let me read it."))
        .then(Turn::calls(&read))
        .then(Turn::thinks("There "))
        .then(Turn::thinks("it is."))
        .then(Turn::says("It returns 42."))
        .done()
}

/// Every chunk of a live turn names its message (`messageId`): the pieces
/// of one thought share it, and the answer, each thought and the footer are
/// messages of their own.
#[tokio::test]
async fn a_live_turns_chunks_name_their_messages() {
    let ((), harness) = run(
        Script::new().on("think, read, think and answer", messages()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "think, read, think and answer").await
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let chunks = chunk_messages(&client.updates);
    let texts: Vec<(&str, &str)> = chunks
        .iter()
        .map(|(kind, text, _)| (*kind, text.as_str()))
        .collect();
    assert_eq!(
        texts[..6],
        [
            ("thought", "Where "),
            ("thought", "is it?"),
            ("agent", "Let me read it."),
            ("thought", "There "),
            ("thought", "it is."),
            ("agent", "It returns 42."),
        ],
        "{texts:?}"
    );
    assert_eq!(chunks.len(), 7, "and the footer: {texts:?}");
    let ids: Vec<&str> = chunks
        .iter()
        .map(|(kind, text, id)| {
            id.as_deref()
                .unwrap_or_else(|| panic!("{kind} {text:?} has no message id"))
        })
        .collect();
    assert_eq!(ids[0], ids[1], "one thought, streamed in pieces");
    assert_eq!(ids[3], ids[4], "one thought, streamed in pieces");
    let messages: std::collections::HashSet<&str> = ids.iter().copied().collect();
    assert_eq!(
        messages.len(),
        5,
        "two thoughts, two texts and the footer: {ids:?}"
    );
}

#[tokio::test]
async fn a_mentioned_file_reaches_the_agent_as_an_at_reference() {
    let ((), harness) = run(
        Script::new().on("@/proj/src/lib.rs\n explain", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![
                    ContentBlock::Resource(EmbeddedResource::new(
                        EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
                            String::new(),
                            "file:///proj/src/lib.rs".to_string(),
                        )),
                    )),
                    ContentBlock::Text(TextContent::new(" explain".to_string())),
                ],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.chats, ["@/proj/src/lib.rs\n explain"]);
}
