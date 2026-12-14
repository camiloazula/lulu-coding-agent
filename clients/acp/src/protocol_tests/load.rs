//! A reopened session: its held calls, its steps, its transcript and its diff's folder.

use super::*;

/// The model's own history cannot tell a guard's refusal from a failed call;
/// the session's trace record can. Reopening a session replays a call the
/// record names as held as the live turn showed it (completed, `held by
/// lulu`, lulu's notice), and a call it does not name as the failure it was.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_reopened_session_shows_a_held_call_as_held() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            use agent::turn::trace::RecordWriter;
            let cwd = harness.dir.0.clone();
            let refusal = agent::capabilities_core::error_envelope("repeated call: not run again");
            let call = |id: &str, path: &str| Part::ToolCall {
                id: id.into(),
                name: "read".into(),
                args: json!({ "path": path }),
            };
            let result = |id: &str| Part::ToolResult {
                call_id: id.into(),
                content: refusal.clone().into(),
            };
            let messages = vec![
                Message::user("read it again"),
                Message::new(
                    Role::Assistant,
                    vec![call("held", "a.rs"), call("failed", "b.rs")],
                ),
                Message::new(Role::User, vec![result("held"), result("failed")]),
                Message::new(
                    Role::Assistant,
                    vec![Part::Text {
                        content: "Done.".into(),
                    }],
                ),
            ];
            // The record the run wrote of that turn: the first call held back.
            let mut turn = agent::turn::Transcript::new();
            turn.begin(Some(agent::turn::UserMessage {
                text: "read it again".to_string(),
                verb_len: None,
            }));
            for (id, path, held) in [
                ("held", "a.rs", Some(agent::Held::Repeated)),
                ("failed", "b.rs", None),
            ] {
                let args = json!({ "path": path });
                turn.apply(&AgentEvent::ToolStart {
                    label: agent::capabilities_core::tool_label("read", &args),
                    name: "read".to_string(),
                    args,
                    call_id: id.to_string(),
                });
                turn.apply(&AgentEvent::ToolEnd {
                    call_id: id.to_string(),
                    result: refusal.clone(),
                    held,
                });
            }
            turn.apply(&AgentEvent::TextDelta {
                data: "Done.".to_string(),
            });
            turn.apply(&AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            });
            turn.apply(&AgentEvent::TurnIdle);
            let lines = RecordWriter::new(None).turn_lines(&turn, 0, "r1");
            assert!(!lines.is_empty(), "the turn is recorded");
            let id = harness
                .store
                .reserve_session_id(&cwd)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .append_trace(&id, lines)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new(id, cwd))
                .block_task()
                .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let ends: HashMap<_, _> = call_ends(&client).into_iter().collect();
    let held = &ends["held"];
    assert_eq!(
        serde_json::to_value(held.status).unwrap(),
        json!("completed")
    );
    assert_eq!(held.title.as_deref(), Some("Read a.rs · held by lulu"));
    assert_eq!(
        shown(held),
        [Shown::Text(agent::Held::Repeated.notice().to_string())]
    );
    assert_eq!(
        serde_json::to_value(ends["failed"].status).unwrap(),
        json!("failed"),
        "a call the record does not name stays the failure it was"
    );
}

/// A session whose record keeps what its turn did reopens with the turn's
/// steps: each recorded call is announced and ended in its place, between
/// your message and the answer, under an id of the replay's own, and every
/// chunk names its message.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_reopened_session_replays_its_recorded_steps_as_calls() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            use agent::turn::trace::RecordWriter;
            let cwd = harness.dir.0.clone();
            let mut turn = agent::turn::Transcript::new();
            turn.begin(Some(agent::turn::UserMessage {
                text: "read both".to_string(),
                verb_len: None,
            }));
            for (path, result) in [
                ("a.rs", json!({ "code": "ok", "summary": "FILE a.rs" })),
                ("b.rs", json!({ "code": "error", "error": "no such file" })),
            ] {
                let args = json!({ "path": path });
                // The model gave both calls one id; the replay must not.
                turn.apply(&AgentEvent::ToolStart {
                    label: agent::capabilities_core::tool_label("read", &args),
                    name: "read".to_string(),
                    args,
                    call_id: "call_0".to_string(),
                });
                turn.apply(&AgentEvent::ToolEnd {
                    call_id: "call_0".to_string(),
                    result: result.to_string(),
                    held: None,
                });
            }
            turn.apply(&AgentEvent::TextDelta {
                data: "One of them.".to_string(),
            });
            turn.apply(&AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            });
            turn.apply(&AgentEvent::TurnIdle);
            let lines = RecordWriter::new(None).turn_lines(&turn, 0, "r1");
            let mut messages = vec![
                Message::user("read both"),
                Message::assistant_text("One of them."),
            ];
            for message in &mut messages {
                message.run_id = Some("r1".into());
            }
            let id = harness
                .store
                .reserve_session_id(&cwd)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .append_trace(&id, lines)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new(id, cwd))
                .block_task()
                .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let shown: Vec<&str> = update_kinds(&client.updates)
        .into_iter()
        .filter(|kind| *kind != "commands")
        .collect();
    assert_eq!(
        shown,
        [
            "user",
            "call",
            "call_update",
            "call",
            "call_update",
            "agent",
            "thought"
        ],
        "your message, the steps, the answer, the footer"
    );
    let ids = ["lulu-saved-r1-call-1", "lulu-saved-r1-call-2"];
    assert_eq!(
        call_statuses(&client.updates, ids[0]),
        [json!("in_progress"), json!("completed")]
    );
    assert_eq!(
        call_statuses(&client.updates, ids[1]),
        [json!("in_progress"), json!("failed")]
    );
    let chunks = chunk_messages(&client.updates);
    let named: Vec<Option<&str>> = chunks.iter().map(|(.., id)| id.as_deref()).collect();
    assert_eq!(
        named,
        [
            Some("lulu-saved-r1-you"),
            Some("lulu-saved-r1-1"),
            Some("lulu-saved-r1-2")
        ],
        "{chunks:?}"
    );
    assert_eq!(chunks[1].1, "One of them.");
    assert!(chunks[2].1.starts_with("2 steps · "), "{chunks:?}");
}

#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_saved_session_is_listed_and_reopens_with_its_transcript() {
    let (listed, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let cwd = harness.dir.0.clone();
            let messages = vec![
                Message::user("what does add return?"),
                Message::new(
                    Role::Assistant,
                    vec![Part::Text {
                        content: "42".into(),
                    }],
                ),
            ];
            let id = harness
                .store
                .reserve_session_id(&cwd)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .save_transcript(&id, &messages, "openai:alpha", &cwd.to_string_lossy())
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let listed = cx
                .send_request(ListSessionsRequest::new().cwd(cwd.clone()))
                .block_task()
                .await?;
            let loaded = cx
                .send_request(LoadSessionRequest::new(id.clone(), cwd))
                .block_task()
                .await?;
            assert!(loaded.config_options.is_some());
            Ok((listed, id))
        },
    )
    .await;
    let (listed, id) = listed;
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].session_id.0.as_ref(), id);
    assert_eq!(
        listed.sessions[0].title.as_deref(),
        Some("what does add return?")
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.loaded, [id]);
    let client = harness.client.lock().unwrap();
    let kinds = update_kinds(&client.updates);
    assert_eq!(
        &kinds[..3],
        ["agent", "user", "agent"],
        "the notice, then the transcript: {kinds:?}"
    );
    // A turn saved without a record of its steps is the words alone, under
    // the notice the TUI and the app give such turns: a message (an editor
    // folds a thought), before the turns it is about.
    assert!(
        matches!(
            &client.updates[0],
            SessionUpdate::AgentMessageChunk(chunk)
                if matches!(&chunk.content, ContentBlock::Text(text)
                    if text.text == agent::present::UNRECORDED)
        ),
        "{:?}",
        client.updates[0]
    );
}

/// An editor reopening the thread of an archived conversation (`session/load`)
/// takes it out of the archive, and is told in the agent's words.
#[tokio::test]
async fn reopening_an_archived_session_says_it_was_restored() {
    let (id, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let id = saved_session(harness).await?;
            agent::sessions::archive(harness.store.as_ref(), &id, true, false).await;
            harness
                .seen
                .lock()
                .unwrap()
                .restores
                .insert(id.clone(), "Restored earlier".to_string());
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new(id.clone(), harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok(id)
        },
    )
    .await;
    assert_eq!(harness.seen.lock().unwrap().loaded, [id]);
    let client = harness.client.lock().unwrap();
    assert!(
        agent_messages(&client).contains(&"Restored earlier".to_string()),
        "{:?}",
        agent_messages(&client)
    );
}

#[tokio::test]
async fn an_unknown_session_reopens_empty_under_its_id() {
    let ((), harness) = run(
        Script::new().on("hello", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new("lulu-1", harness.dir.0.clone()))
                .block_task()
                .await?;
            cx.send_request(PromptRequest::new(
                "lulu-1",
                vec![ContentBlock::Text(TextContent::new("hello".to_string()))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert!(seen.loaded.is_empty(), "nothing is saved to load");
    assert!(
        !harness
            .client
            .lock()
            .unwrap()
            .updates
            .iter()
            .any(|update| matches!(
                update,
                SessionUpdate::AgentMessageChunk(chunk)
                    if matches!(&chunk.content, ContentBlock::Text(text)
                        if text.text == agent::present::UNRECORDED)
            )),
        "a session reopened empty has no turns to say anything about"
    );
    assert_eq!(
        seen.resets,
        ["lulu-1"],
        "the reopened thread starts a fresh session, and only it does"
    );
    assert_eq!(seen.global_resets, 0);
    assert_eq!(seen.chat_sessions, ["lulu-1"], "its turns run under its id");
}

/// A session reopened from another folder replays its diffs under the folder
/// it ran in, the one its paths are relative to, not the load request's.
#[tokio::test]
async fn a_loaded_sessions_diff_names_the_folder_it_ran_in() {
    let (paths, _) = loaded_diff_paths("/elsewhere/project").await;
    assert_eq!(paths, [PathBuf::from("/elsewhere/project/src/a.rs")]);
}

/// A session saved under a relative folder (its working directory was
/// unknown) replays its diffs under the load request's folder: a diff path
/// is always absolute.
#[tokio::test]
async fn a_loaded_session_saved_under_no_known_folder_uses_the_requests() {
    let (paths, cwd) = loaded_diff_paths(".").await;
    assert_eq!(paths, [cwd.join("src/a.rs")]);
}

/// The diff paths a load replays for a session saved under `saved_in` that
/// edited `src/a.rs`, and the folder the load request named.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loaded_diff_paths(saved_in: &'static str) -> (Vec<PathBuf>, PathBuf) {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let cwd = harness.dir.0.clone();
            let call = Part::ToolCall {
                id: "c1".into(),
                name: "edit".into(),
                args: json!({ "path": "src/a.rs" }),
            };
            let result = Part::ToolResult {
            call_id: "c1".into(),
            content: json!({
                "code": "ok",
                "summary": "EDITED src/a.rs",
                "data": { "path": "src/a.rs", "before": "let a = 1;\n", "after": "let a = 2;\n" },
            })
            .to_string()
            .into(),
        };
            let messages = vec![
                Message::user("bump a"),
                Message::new(Role::Assistant, vec![call]),
                Message::new(Role::User, vec![result]),
                Message::assistant_text("Done."),
            ];
            let id = harness
                .store
                .reserve_session_id(Path::new(saved_in))
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            harness
                .store
                .save_transcript(&id, &messages, "openai:alpha", saved_in)
                .await
                .map_err(|e| util::internal_error(e.to_string()))?;
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new(id, cwd))
                .block_task()
                .await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let paths: Vec<PathBuf> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update) => update.fields.content.as_ref(),
            _ => None,
        })
        .flatten()
        .filter_map(|content| match content {
            ToolCallContent::Diff(diff) => Some(diff.path.clone()),
            _ => None,
        })
        .collect();
    (paths, harness.dir.0.clone())
}
