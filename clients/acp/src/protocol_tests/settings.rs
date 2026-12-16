//! A session's mode, effort and profile: where a new session starts, and what is announced.

use super::*;

/// The `mode` option's current value in `options`.
fn mode_value(options: &[SessionConfigOption]) -> serde_json::Value {
    option_value(options, "mode")
}

/// An effort chosen on session A is saved as the default, so session B,
/// opened after, starts at it, over the wire. The change applies without
/// waiting for the prompt boundary, names A's own session, and each thread
/// reports its own level through the config options and `/effort`; `/effort`
/// tells the editor, so the effort selector follows.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn effort_on_one_session_is_where_a_new_session_starts() {
    let ((a_options, b_options), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            let a_options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    a.clone(),
                    "effort",
                    "high",
                ))
                .block_task()
                .await?
                .config_options;
            let b = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            for session_id in [&b, &a] {
                prompt(&cx, session_id, "/effort").await?;
            }
            prompt(&cx, &b, "/effort xhigh").await?;
            let b_options = cx
                .send_request(SetSessionConfigOptionRequest::new(b, "mode", "manual"))
                .block_task()
                .await?
                .config_options;
            Ok((a_options, b_options))
        },
    )
    .await;
    assert_eq!(option_value(&a_options, "effort"), "high");
    assert_eq!(option_value(&b_options, "effort"), "xhigh");
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [
            format!("{RESERVED_ID}=effort=high"),
            format!("{NEXT_RESERVED_ID}=effort=xhigh"),
            format!("{NEXT_RESERVED_ID}=mode=manual"),
        ]
    );
    let client = harness.client.lock().unwrap();
    let reports: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) if text.text.contains("| current |") => {
                    Some(text.text.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert!(
        reports[0].contains("| current | high |"),
        "B starts at the saved default: {}",
        reports[0]
    );
    assert!(
        reports[1].contains("| current | high |"),
        "A: {}",
        reports[1]
    );
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::ConfigOptionUpdate(update)
            if option_value(&update.config_options, "effort") == "xhigh"
    )));
}

/// The skill commands in every `available_commands_update` the client got,
/// in order.
fn advertised_skills(client: &ClientSide) -> Vec<String> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AvailableCommandsUpdate(update) => Some(update),
            _ => None,
        })
        .flat_map(|update| &update.available_commands)
        .filter(|command| command.name.ends_with("-skill"))
        .map(|command| command.name.clone())
        .collect()
}

/// A profile chosen on session A is saved as the default, so session B,
/// opened after, starts with it. The change names A's own session and applies
/// without waiting for the prompt boundary; each thread reports its own
/// profile and lists its own profile's skills, and `/profile` takes an alias
/// and tells the editor, so the selector follows.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn a_profile_on_one_session_is_where_a_new_session_starts() {
    let ((a_options, b_options), harness) =
        run(Script::new(), "allow", None, async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            let a_options = cx
                .send_request(SetSessionConfigOptionRequest::new(a, "profile", "claude"))
                .block_task()
                .await?
                .config_options;
            let b = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            let b_options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    b.clone(),
                    "mode",
                    "manual",
                ))
                .block_task()
                .await?
                .config_options;
            prompt(&cx, &b, "/profile Codex").await?;
            Ok((a_options, b_options))
        })
        .await;
    assert_eq!(option_value(&a_options, "profile"), "claude");
    assert_eq!(option_value(&b_options, "profile"), "claude");
    let seen = harness.seen.lock().unwrap();
    assert_eq!(
        seen.settings,
        [
            format!("{RESERVED_ID}=profile=claude"),
            format!("{NEXT_RESERVED_ID}=mode=manual"),
            format!("{NEXT_RESERVED_ID}=profile=agents"),
        ]
    );
    assert!(
        seen.command_sessions.iter().any(|id| id == RESERVED_ID),
        "A's commands are A's: {:?}",
        seen.command_sessions
    );
    let client = harness.client.lock().unwrap();
    let skills = advertised_skills(&client);
    assert!(skills.contains(&"claude-skill".to_string()), "{skills:?}");
    assert_eq!(skills.last().map(String::as_str), Some("agents-skill"));
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::ConfigOptionUpdate(update)
            if option_value(&update.config_options, "profile") == "agents"
    )));
    drop(client);
    assert_eq!(seen.config_reloads, 0, "nothing is rebuilt or rewritten");
}

#[tokio::test]
async fn config_options_change_the_agent_and_answer_with_the_refreshed_set() {
    let (options, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let response = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id, "mode", "bypass",
                ))
                .block_task()
                .await?;
            Ok(response.config_options)
        },
    )
    .await;
    assert_eq!(mode_value(&options), "bypass");
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [format!("{RESERVED_ID}=mode=bypass")],
        "the change names the thread's own session"
    );
}

/// `bypass` on session A is saved as the default, so session B, opened
/// after, starts in it, over the wire. Each thread reports its own mode,
/// through the config options and `/permissions`, and only A's session's
/// change reached the agent as a session setting.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn bypass_on_one_session_is_where_a_new_session_starts() {
    let ((a_options, b_options), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
                .block_task()
                .await?;
            // B opens after A chose its mode: opening it must not reset A.
            let b = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            for session_id in [&b, &a] {
                cx.send_request(PromptRequest::new(
                    session_id.clone(),
                    vec![ContentBlock::Text(TextContent::new(
                        "/permissions".to_string(),
                    ))],
                ))
                .block_task()
                .await?;
            }
            // A no-op change on each reports each thread's options.
            let a_options = cx
                .send_request(SetSessionConfigOptionRequest::new(a, "mode", "bypass"))
                .block_task()
                .await?
                .config_options;
            let b_options = cx
                .send_request(SetSessionConfigOptionRequest::new(b, "mode", "manual"))
                .block_task()
                .await?
                .config_options;
            Ok((a_options, b_options))
        },
    )
    .await;
    assert_eq!(mode_value(&a_options), "bypass");
    assert_eq!(mode_value(&b_options), "manual");
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [
            format!("{RESERVED_ID}=mode=bypass"),
            format!("{RESERVED_ID}=mode=bypass"),
            format!("{NEXT_RESERVED_ID}=mode=manual"),
        ]
    );
    let client = harness.client.lock().unwrap();
    let reports: Vec<String> = client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match &chunk.content {
                ContentBlock::Text(text) if text.text.contains("| mode |") => {
                    Some(text.text.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert!(
        reports[0].contains("| mode | bypass |"),
        "B starts in the saved default: {}",
        reports[0]
    );
    assert!(
        reports[1].contains("| mode | bypass |"),
        "A: {}",
        reports[1]
    );
}

/// `/permissions <mode>` changes the thread's session and tells the editor,
/// so its mode picker follows.
#[tokio::test]
async fn the_permissions_command_announces_the_new_mode() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(PromptRequest::new(
                session_id,
                vec![ContentBlock::Text(TextContent::new(
                    "/permissions auto".to_string(),
                ))],
            ))
            .block_task()
            .await?;
            Ok(())
        },
    )
    .await;
    assert_eq!(
        harness.seen.lock().unwrap().settings,
        [format!("{RESERVED_ID}=mode=auto")]
    );
    let client = harness.client.lock().unwrap();
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::CurrentModeUpdate(update) if update.current_mode_id.0.as_ref() == "auto"
    )));
    assert!(client.updates.iter().any(|update| matches!(
        update,
        SessionUpdate::ConfigOptionUpdate(update) if mode_value(&update.config_options) == "auto"
    )));
}

/// The `current_mode_update`s the editor received, in order.
fn announced_modes(client: &ClientSide) -> Vec<String> {
    client
        .updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::CurrentModeUpdate(update) => Some(update.current_mode_id.0.to_string()),
            _ => None,
        })
        .collect()
}

/// Opening, loading or reopening another thread leaves a thread's own mode
/// alone, in what ACP reports and in what the agent enforces. Thread B's
/// choice (`bypass`), saved as the configured default, is looser than thread
/// A's (`manual`), so a reset of A would silently let its writes through.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn opening_or_loading_another_thread_keeps_a_threads_stricter_mode() {
    let (saved, harness) = run(
        Script::new()
            .default_mode("bypass")
            .on("run it", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let cwd = harness.dir.0.clone();
            let a = initialize_and_open(&cx, &cwd).await?;
            cx.send_request(SetSessionModeRequest::new(a.clone(), "manual"))
                .block_task()
                .await?;
            let b = cx
                .send_request(NewSessionRequest::new(cwd.clone()))
                .block_task()
                .await?
                .session_id;
            cx.send_request(SetSessionModeRequest::new(b.clone(), "bypass"))
                .block_task()
                .await?;
            let saved = saved_session(harness).await?;
            cx.send_request(LoadSessionRequest::new(saved.clone(), cwd.clone()))
                .block_task()
                .await?;
            cx.send_request(LoadSessionRequest::new("lulu-9", cwd))
                .block_task()
                .await?;
            for session_id in [&a, &b] {
                prompt(&cx, session_id, "run it").await?;
            }
            prompt(&cx, &a, "/permissions").await?;
            Ok(saved)
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.global_resets, 0, "no boundary reaches every thread");
    assert_eq!(seen.loaded, [saved]);
    assert_eq!(seen.resets, ["lulu-9"]);
    assert_eq!(seen.chat_sessions, [RESERVED_ID, NEXT_RESERVED_ID]);
    assert_eq!(seen.approvals, [ApprovalAnswer::AllowOnce], "only A asked");
    let client = harness.client.lock().unwrap();
    let asked: Vec<&str> = client
        .permission_requests
        .iter()
        .map(|request| request.session_id.0.as_ref())
        .collect();
    assert_eq!(asked, [RESERVED_ID], "A asks; B runs in its bypass");
    assert!(
        client.updates.iter().any(|update| matches!(
            update,
            SessionUpdate::AgentMessageChunk(chunk)
                if matches!(&chunk.content, ContentBlock::Text(text) if text.text.contains("| mode | manual |"))
        )),
        "A still reports its own mode"
    );
    assert!(
        announced_modes(&client).is_empty(),
        "nothing told A's picker another mode"
    );
}

/// Loading a saved session into a thread, or clearing it, returns that
/// thread to the configured default, in the agent and in the editor's mode
/// picker. A thread's own choice is saved as the default too, so thread B's
/// `manual`, chosen after A's `bypass`, is the default A returns to. B is
/// opened first: the thread opened last is the one `/session load` moves.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loading_or_clearing_a_threads_session_announces_the_default() {
    let ((), harness) = run(
        Script::new().on("run it", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let b = initialize_and_open(&cx, &harness.dir.0).await?;
            let a = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            let saved = saved_session(harness).await?;
            cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
                .block_task()
                .await?;
            cx.send_request(SetSessionModeRequest::new(b.clone(), "manual"))
                .block_task()
                .await?;
            prompt(&cx, &a, &format!("/session load {saved}")).await?;
            prompt(&cx, &a, "run it").await?;
            cx.send_request(SetSessionModeRequest::new(a.clone(), "bypass"))
                .block_task()
                .await?;
            cx.send_request(SetSessionModeRequest::new(b, "manual"))
                .block_task()
                .await?;
            prompt(&cx, &a, "/clear").await?;
            prompt(&cx, &a, "run it").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert_eq!(
        announced_modes(&client),
        ["manual", "manual"],
        "the load and the clear each tell the picker"
    );
    assert_eq!(
        client.permission_requests.len(),
        2,
        "both turns ran at the default and asked"
    );
    assert_eq!(
        harness.seen.lock().unwrap().approvals,
        [ApprovalAnswer::AllowOnce, ApprovalAnswer::AllowOnce]
    );
}

/// `/session load` moves the thread to another conversation: the agent resets
/// the one it opens, and the thread ends the one it leaves, so that
/// conversation's state does not outlive it (#510).
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loading_a_session_ends_the_conversation_the_thread_left() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            let saved = saved_session(harness).await?;
            prompt(&cx, &a, &format!("/session load {saved}")).await?;
            Ok(())
        },
    )
    .await;
    let seen = harness.seen.lock().unwrap();
    assert_eq!(
        seen.resets,
        [RESERVED_ID],
        "the conversation the thread opened with is ended"
    );
    assert_eq!(seen.global_resets, 0, "no other thread is reset");
}

/// `/resume load` says what a session keeps, in the words every frontend
/// uses: your messages and its answers, not the steps.
#[tokio::test]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn loading_a_session_says_it_shows_the_words_only() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let a = initialize_and_open(&cx, &harness.dir.0).await?;
            let saved = saved_session(harness).await?;
            prompt(&cx, &a, &format!("/session load {saved}")).await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    assert!(
        client.updates.iter().any(|update| matches!(
            update,
            SessionUpdate::AgentMessageChunk(chunk)
                if matches!(&chunk.content, ContentBlock::Text(text)
                    if text.text.contains(agent::present::SAVED_KEEPS))
        )),
        "{:?}",
        client.updates
    );
}
