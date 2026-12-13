//! An aside, a server out of memory, and the cuts and rejections a reply can meet.

use super::*;

/// `/aside` is a second agent's, never the session's: with no model it
/// answers with the side agent's problem, and with no question its usage;
/// nothing reaches the session agent's op queue either way.
#[tokio::test]
async fn an_aside_never_reaches_the_sessions_agent() {
    let (stops, harness) = run(Script::new(), "allow", None, async |cx, harness| {
        let sid = initialize_and_open(&cx, &harness.dir.0).await?;
        let mut stops = Vec::new();
        for text in ["/aside why?", "/aside"] {
            let response = cx
                .send_request(PromptRequest::new(
                    sid.clone(),
                    vec![ContentBlock::Text(TextContent::new(text))],
                ))
                .block_task()
                .await?;
            stops.push(response.stop_reason);
        }
        Ok(stops)
    })
    .await;
    assert_eq!(stops, [StopReason::EndTurn, StopReason::EndTurn]);
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "✗ No model is selected. Choose one with /model.",
            "✗ Ask a question after /aside."
        ]
    );
    let seen = harness.seen.lock().unwrap();
    assert!(seen.chats.is_empty(), "{:?}", seen.chats);
    assert!(seen.slashes.is_empty(), "{:?}", seen.slashes);
    assert!(seen.retries.is_empty(), "{:?}", seen.retries);
}

/// A server out of memory reaches the editor as the TUI's problem block
/// (§9.10): its own title, the server's words, and the way forward.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_server_out_of_memory_reaches_the_editor_as_its_own_problem() {
    let (stop, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(
                        OUT_OF_MEMORY_PROMPT.to_string(),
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
    assert_eq!(
        messages,
        ["✗ The server ran out of memory\n\
          Model does not fit under the dynamic memory ceiling.\n\
          /retry try again · /compact shrink the conversation · /model cap the context window"]
    );
}

/// A silent cut mid-turn reaches the editor as the TUI's notice (§9.9),
/// after the text held back so far and before the rest of the answer.
#[tokio::test]
async fn a_silent_cut_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(CUT_PROMPT))],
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
        [
            "Reading.",
            "→ The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit",
            "Answered."
        ]
    );
}

/// Blank text ahead of a thought holds nothing back: the thought streams at
/// once, as it did before thoughts could wait behind text.
#[tokio::test]
async fn a_thought_after_blank_text_is_not_held() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    BLANK_THEN_THOUGHT_PROMPT,
                ))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let kinds: Vec<_> = update_kinds(&client.updates)
        .into_iter()
        .filter(|kind| matches!(*kind, "thought" | "agent"))
        .collect();
    // The thought, the answer (blank line and all), then the footer.
    assert_eq!(kinds, ["thought", "agent", "thought"]);
}

/// A reply stopped for repeating itself reaches the editor as the TUI's
/// notice (§9.9), after the text held back so far.
#[tokio::test]
async fn a_repeat_cut_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(REPEAT_CUT_PROMPT))],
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
        [
            "Answered.",
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
        ]
    );
}

/// A cut reply that a gate then rejects is still a draft: it goes to the
/// thoughts (without the loop), the notice follows it, and the only answer is
/// the one that was accepted.
#[tokio::test]
async fn a_repeat_cut_reply_that_is_then_rejected_is_not_sent_as_the_answer() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    REPEAT_CUT_REJECTED_PROMPT,
                ))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped",
            "Final."
        ]
    );
    let thoughts: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(
        thoughts[0].contains("rejected this draft")
            && thoughts[0].contains("Draft.")
            && !thoughts[0].contains("LOOP"),
        "{thoughts:?}"
    );
}

/// New text after a cut reply, with no rejection between, follows the notice:
/// the editor reads the cut text, the notice, then the new text, as the TUI
/// shows them.
#[tokio::test]
async fn text_after_a_repeat_cut_follows_its_notice() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    REPEAT_CUT_THEN_TEXT_PROMPT,
                ))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client),
        [
            "First.",
            "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped",
            "Then."
        ]
    );
}

/// A notice the run raises between a draft and its rejection (a prompt cut, a
/// compaction) does not send the draft as the answer: the editor reads the
/// draft in the thoughts, the notice, then the accepted answer.
#[tokio::test]
async fn a_notice_before_a_rejection_never_sends_the_draft_as_a_message() {
    for (prompt, _) in NOTICE_THEN_REJECTED_PROMPTS {
        let updates = editor_updates_for(prompt).await;
        let messages = message_texts(&updates);
        assert!(
            messages.iter().all(|message| !message.contains("Draft.")),
            "{prompt}: {messages:?}"
        );
        if prompt.contains("compaction") {
            assert!(
                thought_texts(&updates)
                    .iter()
                    .any(|thought| thought.contains("Compacting")),
                "the compacting notice is a thought: {prompt}"
            );
            assert!(
                messages
                    .iter()
                    .all(|message| !message.contains("Compacting")),
                "{prompt}: {messages:?}"
            );
        }
        assert_eq!(
            messages.last().map(String::as_str),
            Some("Final."),
            "{prompt}"
        );
        assert!(
            thought_texts(&updates).iter().any(
                |thought| thought.contains("rejected this draft") && thought.contains("Draft.")
            ),
            "{prompt}"
        );
    }
}

/// Text cut for repeating itself, new text after its notice, then a rejection
/// of both (#318): the editor reads neither piece as a message, only the draft
/// in the thoughts (without the loop), the notice, then the accepted answer.
#[tokio::test]
async fn a_draft_split_by_a_repeat_cut_notice_is_never_a_message() {
    let updates = editor_updates_for(REPEAT_CUT_THEN_TEXT_REJECTED_PROMPT).await;
    let messages = message_texts(&updates);
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages[0].contains("The reply began to repeat itself"));
    assert_eq!(messages[1], "Final.");
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts[0].contains("First.Then.") && !thoughts[0].contains("LOOP"),
        "{thoughts:?}"
    );
}

/// A thought in the response after a cut reply follows the notice, as the TUI
/// shows it: text, notice, thought, then the new text.
#[tokio::test]
async fn a_thought_after_a_repeat_cut_follows_its_notice() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(
                    REPEAT_CUT_THEN_THOUGHT_PROMPT,
                ))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let kinds: Vec<_> = update_kinds(&client.updates)
        .into_iter()
        .filter(|kind| matches!(*kind, "thought" | "agent"))
        .collect();
    // The text, its notice, the thought, the new text, then the footer.
    assert_eq!(kinds, ["agent", "agent", "thought", "agent", "thought"]);
}

/// A thinking cut-off mid-turn reaches the editor as the TUI's notice (§9.9)
/// before the rest of the answer. The text streamed before the thinking is a
/// rejected draft: it goes to the thoughts, never out as a message, even
/// though a thought followed it.
#[tokio::test]
async fn a_thinking_cut_off_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(THINKING_CUT_PROMPT))],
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
        [
            "→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn",
            "Answered."
        ]
    );
    let thoughts: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentThoughtChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    // The draft, the thought held behind it, and the turn's footer.
    assert_eq!(thoughts.len(), 3, "{thoughts:?}");
    assert!(
        thoughts[0].contains("rejected this draft") && thoughts[0].contains("Let me think."),
        "{thoughts:?}"
    );
    assert_eq!(thoughts[1], "hmm", "the held thought follows its draft");
}

/// A thought stopped where the engine has no off switch reaches the editor
/// as the TUI's notice for it: the model was told, not asked again without
/// thinking.
#[tokio::test]
async fn a_stopped_thought_the_model_was_told_of_reaches_the_editor_as_its_notice() {
    let (stop, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(PromptRequest::new(
                    sid,
                    vec![ContentBlock::Text(TextContent::new(THINKING_TOLD_PROMPT))],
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
        [
            "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer",
            "Answered."
        ]
    );
}

/// Run `prompt` against the scripted agent; what the editor was sent.
async fn editor_updates_for(prompt: &'static str) -> Vec<SessionUpdate> {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                sid,
                vec![ContentBlock::Text(TextContent::new(prompt))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    client.updates.clone()
}

const CUT_NOTICE: &str =
    "\n\n→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn\n\n";

/// A reply cut at the length limit and continued keeps its first part when the
/// continuation is stopped for thinking too long (#319): only the stream that
/// was stopped is a draft, so the editor reads the first part as a message,
/// the draft in the thoughts, the notice, then the rest of the reply.
#[tokio::test]
async fn a_cut_after_a_continuation_leaves_the_earlier_reply_a_message() {
    let updates = editor_updates_for(CONTINUED_THEN_CUT_PROMPT).await;
    assert_eq!(message_texts(&updates), ["Hello wor", CUT_NOTICE, "ld!"]);
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts[0].contains("rejected this draft")
            && thoughts[0].contains("ld draft")
            && !thoughts[0].contains("Hello wor"),
        "only the stopped stream is the draft: {thoughts:?}"
    );
    let order: Vec<&str> = update_kinds(&updates)
        .into_iter()
        .filter(|kind| matches!(*kind, "thought" | "agent"))
        .collect();
    assert_eq!(
        order[..4],
        ["agent", "thought", "agent", "agent"],
        "first part, draft, notice, rest: {order:?}"
    );
}

/// The first part of a continued reply is still held after a cut, because the
/// reply it joins may yet be rejected whole (a gate judges the joined text, and
/// ACP cannot take a message chunk back): the veto takes back the first part
/// with the rest, and the editor reads only the rewrite as the answer.
#[tokio::test]
async fn a_veto_after_a_cut_continuation_takes_back_the_whole_reply() {
    let updates = editor_updates_for(CONTINUED_THEN_CUT_VETOED_PROMPT).await;
    assert_eq!(message_texts(&updates), [CUT_NOTICE, "Rewritten."]);
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts[0].contains("grounding rejected this draft")
            && thoughts[0].contains("Hello world!"),
        "the vetoed reply is the first part joined to the rest: {thoughts:?}"
    );
    assert!(
        thoughts[1].contains("lulu rejected this draft") && thoughts[1].contains("ld draft"),
        "the stopped stream's draft follows, as the TUI orders its rows: {thoughts:?}"
    );
}

/// The same when the retry is cut off at the length limit again and the turn
/// ends incomplete: the first part was never the answer, so it is narration,
/// in the thoughts, as the TUI and one-shot show it.
#[tokio::test]
async fn an_incomplete_turn_after_a_cut_continuation_has_no_answer_text() {
    let updates = editor_updates_for(CONTINUED_THEN_CUT_INCOMPLETE_PROMPT).await;
    let messages = message_texts(&updates);
    assert!(
        messages
            .iter()
            .all(|message| !message.contains("Hello wor")),
        "{messages:?}"
    );
    let thoughts = thought_texts(&updates);
    assert!(
        thoughts.iter().any(|thought| thought.contains("Hello wor")),
        "{thoughts:?}"
    );
}

/// Thoughts around the stopped stream's text (#319), in the order the TUI shows
/// them: the one before its text stays with the first part of the reply, then
/// the draft's notice, then the one inside the draft.
#[tokio::test]
async fn thoughts_around_a_cut_streams_text_stay_with_the_part_they_follow() {
    let updates = editor_updates_for(CONTINUED_THOUGHTS_PROMPT).await;
    assert_eq!(message_texts(&updates), ["Hello wor", CUT_NOTICE, "ld!"]);
    let thoughts = thought_texts(&updates);
    assert_eq!(thoughts[0], "t1");
    assert!(thoughts[1].contains("ld draft"), "{thoughts:?}");
    assert_eq!(
        thoughts[2], "t2",
        "the thought inside the draft follows its notice"
    );
}

/// Text, a thought, more text, then a rejection (#318): all of the text is the
/// draft, though a thought came between its pieces, and none of it is sent as
/// a message.
#[tokio::test]
async fn a_draft_split_by_a_thought_is_never_a_message() {
    let updates = editor_updates_for(TEXT_THOUGHT_TEXT_REJECTED_PROMPT).await;
    assert_eq!(message_texts(&updates), ["Final."]);
    let thoughts = thought_texts(&updates);
    assert!(thoughts[0].contains("First.Second."), "{thoughts:?}");
    assert_eq!(thoughts[1], "hmm");
}

/// A limit learned from a refusal for memory shows in `/settings` as the
/// input limit with its source, in the words `/model` and `/status` use.
#[tokio::test]
async fn settings_show_a_learned_memory_limit() {
    let model: ModelRef = "openai:memory-acp".parse().unwrap();
    agent::providers::resolve_model(&model, &Config::default()).memory_limit(Some(13_000));
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:memory-acp"),
        async |cx, harness| {
            let sid = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &sid, "/settings").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("| Input limit | 13,000 tokens, learned from an out-of-memory refusal |"),
        "{text}"
    );
}
