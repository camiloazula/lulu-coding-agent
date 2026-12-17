//! Agent-event tests of a turn's state: approvals, steps, settings mid-turn, a disconnect, a save.

use super::*;

/// An approval request opens the question card, which offers the
/// session choice exactly when the request names a rule, in its words.
#[tokio::test]
async fn an_approval_request_opens_the_card_with_the_offered_rule() {
    use crate::app::question::ApprovalChoice;
    for (session_rule, choices) in [
        (
            Some("cargo test".to_string()),
            vec![
                ApprovalChoice::AllowOnce,
                ApprovalChoice::AllowForSession,
                ApprovalChoice::Deny,
            ],
        ),
        (None, vec![ApprovalChoice::AllowOnce, ApprovalChoice::Deny]),
    ] {
        let mut app = test_app();
        app.start_stream();
        apply_agent_event(
            &mut app,
            AgentEvent::ApprovalRequest {
                approval_id: 9,
                tool_name: "bash".to_string(),
                label: agent::capabilities_core::tool_label(
                    "bash",
                    &serde_json::json!({"command": "cargo test --lib"}),
                ),
                args: serde_json::json!({"command": "cargo test --lib"}),
                call_id: "c1".to_string(),
                session_rule: session_rule.clone(),
                findings: Vec::new(),
            },
        )
        .await;
        let prompt = app.turn.approval_prompt.as_ref().expect("the card");
        assert_eq!(prompt.approval_id, 9);
        assert_eq!(prompt.session_rule, session_rule);
        assert_eq!(prompt.choices(), choices);
        assert_eq!(prompt.title(), "Run a command?");
    }
}

/// A step shows the label its `ToolStart` carries, never the tool's id;
/// the approval that follows it asks in the same words (the run names
/// the call in both by the label the tool declared).
#[tokio::test]
async fn a_step_and_its_approval_read_as_the_label_the_tool_declared() {
    let mut app = test_app();
    app.start_stream();
    let args = serde_json::json!({ "path": "shot.png" });
    let label = crate::registration::label_of("describe_image", &args);
    apply_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "describe_image".to_string(),
            label: label.clone(),
            args: args.clone(),
            call_id: "c1".to_string(),
        },
    )
    .await;
    let Some(TurnBlock::ToolCall { label: shown, .. }) = &app.conversation.transcript.active_block
    else {
        panic!("the step is live");
    };
    assert_eq!(shown, &label);
    assert_eq!(label.text(), "Describe shot.png");
    apply_agent_event(
        &mut app,
        AgentEvent::ApprovalRequest {
            approval_id: 3,
            tool_name: "describe_image".to_string(),
            label: label.clone(),
            args,
            call_id: "c1".to_string(),
            session_rule: None,
            findings: Vec::new(),
        },
    )
    .await;
    let prompt = app.turn.approval_prompt.as_ref().expect("the card");
    assert_eq!(prompt.title(), "Describe shot.png?");
}

/// A clamped `bash` step (`truncated`) prints as a whole one does: its
/// row carries the done glyph, never the failure mark.
#[tokio::test]
async fn a_clamped_bash_step_prints_as_done() {
    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);
    let args = serde_json::json!({ "command": "seq 1 6000" });
    apply_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: crate::registration::label_of("bash", &args),
            args: args.clone(),
            call_id: "c1".to_string(),
        },
    )
    .await;
    apply_agent_event(
        &mut app,
        AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"truncated","summary":"exit=0: 1","data":{"exit":0,"output":"1\n…[9000 chars omitted]…\n6000","truncated":true,"total_bytes":25000}}"#
                .to_string(),
            held: None,
        },
    )
    .await;
    apply_agent_event(
        &mut app,
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
    )
    .await;
    apply_agent_event(&mut app, AgentEvent::TurnIdle).await;
    printed.extend(flush(&mut app));

    let steps: Vec<&String> = printed
        .iter()
        .filter(|row| row.contains("seq 1 6000"))
        .collect();
    assert_eq!(steps.len(), 1, "printed once: {printed:?}");
    assert!(steps[0].starts_with("  ✓ "), "{}", steps[0]);
    assert!(!steps[0].contains('✗'), "{}", steps[0]);
}

#[tokio::test]
async fn done_renders_output_but_queue_waits_for_turn_idle() {
    let mut app = test_app();
    app.start_stream();
    app.append_text("answer");

    apply_agent_event(
        &mut app,
        AgentEvent::Done {
            input_tokens: 2,
            output_tokens: 1,
        },
    )
    .await;

    assert!(app.turn.is_streaming);
    assert!(matches!(
        app.conversation.transcript.pending_blocks.first(),
        Some(TurnBlock::Text { text }) if text == "answer"
    ));

    apply_agent_event(&mut app, AgentEvent::TurnIdle).await;
    assert!(!app.turn.is_streaming);
}

/// The message the person sent opens the turn the transcript lists, and
/// it is the first block the TUI prints for it.
#[tokio::test]
async fn a_message_opens_the_turn_the_transcript_lists() {
    let mut app = test_app();
    app.start_turn("map the shell card code".to_string(), None);
    apply_agent_event(
        &mut app,
        AgentEvent::TextDelta {
            data: "It lives in tui/shell.rs. More.".to_string(),
        },
    )
    .await;
    let transcript = &app.conversation.transcript;
    let [turn] = transcript.turns().try_into().expect("one turn");
    assert_eq!(turn.message, Some("map the shell card code"));
    assert!(!turn.done);
    assert!(matches!(
        transcript.pending_blocks.first(),
        Some(TurnBlock::UserBar { text, .. }) if text == "map the shell card code"
    ));
}

/// The meter follows the turn (§9.3): a count mid-turn moves it, and the
/// turn keeps streaming.
#[tokio::test]
async fn a_count_mid_turn_moves_the_meter() {
    let mut app = test_app();
    app.start_stream();
    for used in [1_200, 9_100] {
        apply_agent_event(
            &mut app,
            AgentEvent::ContextUsage {
                used_tokens: used,
                window_tokens: 32_768,
                split: agent::ContextSplit::default(),
            },
        )
        .await;
        assert_eq!(app.turn.context_used_tokens, used);
    }
    assert_eq!(app.turn.context_window_tokens, 32_768);
    assert!(app.turn.is_streaming, "a count does not end the turn");
}

#[tokio::test]
async fn clear_suppression_ignores_old_turn_events_until_session_cleared() {
    let mut app = test_app();
    app.start_stream();
    app.turn.suppress_agent_events_until_session_cleared = true;

    apply_agent_event(
        &mut app,
        AgentEvent::TextDelta {
            data: "old answer".to_string(),
        },
    )
    .await;
    apply_agent_event(
        &mut app,
        AgentEvent::Done {
            input_tokens: 10,
            output_tokens: 5,
        },
    )
    .await;
    apply_agent_event(
        &mut app,
        AgentEvent::SessionSaved {
            session_id: "old-session".to_string(),
        },
    )
    .await;

    assert!(app.turn.suppress_agent_events_until_session_cleared);
    assert!(app.turn.is_streaming);
    assert!(app.conversation.transcript.active_block.is_none());
    assert!(app.conversation.transcript.pending_blocks.is_empty());
    assert!(app.session_id.is_none());

    apply_agent_event(&mut app, AgentEvent::SessionCleared).await;

    assert!(!app.turn.suppress_agent_events_until_session_cleared);
    assert!(!app.turn.is_streaming);
    assert!(app.session_id.is_none());
}

/// A mode change confirmed mid-turn reaches the status row without
/// touching the stream; another session's change is not shown, and a
/// session boundary returns to the configured default.
#[tokio::test]
async fn a_setting_change_mid_turn_updates_the_status_not_the_stream() {
    let mut app = test_app();
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    app.append_text("partial");
    let changed = |session_id: &str, value: &str| AgentEvent::SessionSettingChanged {
        session_id: session_id.to_string(),
        name: "mode".to_string(),
        value: value.to_string(),
        was: None,
    };

    apply_agent_event(&mut app, changed("s-1", "bypass")).await;
    assert_eq!(app.permission_mode(), capability_permission::Mode::Bypass);
    assert!(app.turn.is_streaming, "the turn keeps streaming");
    assert!(matches!(
        &app.conversation.transcript.active_block,
        Some(TurnBlock::Text { text }) if text == "partial"
    ));
    assert!(
        app.conversation.transcript.pending_blocks.is_empty(),
        "no transcript row"
    );

    apply_agent_event(&mut app, changed("s-2", "auto")).await;
    assert_eq!(app.permission_mode(), capability_permission::Mode::Bypass);

    apply_agent_event(&mut app, AgentEvent::SessionCleared).await;
    assert_eq!(app.permission_mode(), capability_permission::Mode::Auto);
}

/// An effort change confirmed mid-turn reaches the status row the same
/// way: no transcript row, the stream untouched, and a boundary returns
/// to the configured default.
#[tokio::test]
async fn an_effort_change_mid_turn_updates_the_status_not_the_stream() {
    let mut app = test_app();
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    app.append_text("partial");
    let changed = |session_id: &str, value: &str| AgentEvent::SessionSettingChanged {
        session_id: session_id.to_string(),
        name: "effort".to_string(),
        value: value.to_string(),
        was: None,
    };

    apply_agent_event(&mut app, changed("s-1", "xhigh")).await;
    assert_eq!(app.effort_level(), "xhigh");
    assert!(app.turn.is_streaming, "the turn keeps streaming");
    assert!(matches!(
        &app.conversation.transcript.active_block,
        Some(TurnBlock::Text { text }) if text == "partial"
    ));
    assert!(app.conversation.transcript.pending_blocks.is_empty());

    apply_agent_event(&mut app, changed("s-2", "none")).await;
    assert_eq!(app.effort_level(), "xhigh", "another session's");

    apply_agent_event(&mut app, AgentEvent::SessionCleared).await;
    assert_eq!(app.effort_level(), agent::config::DEFAULT_EFFORT);
}

/// A profile change confirmed mid-turn is recorded the same way: no
/// transcript row, the stream untouched, another session's ignored, and
/// a boundary returns to the configured default.
#[tokio::test]
async fn a_profile_change_mid_turn_updates_the_session_not_the_stream() {
    let mut app = test_app();
    app.session_id = Some("s-1".to_string());
    app.start_stream();
    app.append_text("partial");
    let changed = |session_id: &str, value: &str| AgentEvent::SessionSettingChanged {
        session_id: session_id.to_string(),
        name: "profile".to_string(),
        value: value.to_string(),
        was: None,
    };

    apply_agent_event(&mut app, changed("s-1", "claude")).await;
    assert_eq!(app.profile(), agent::config::Profile::Claude);
    assert!(app.turn.is_streaming, "the turn keeps streaming");
    assert!(matches!(
        &app.conversation.transcript.active_block,
        Some(TurnBlock::Text { text }) if text == "partial"
    ));
    assert!(app.conversation.transcript.pending_blocks.is_empty());

    apply_agent_event(&mut app, changed("s-2", "agents")).await;
    assert_eq!(
        app.profile(),
        agent::config::Profile::Claude,
        "another session's"
    );

    apply_agent_event(&mut app, AgentEvent::SessionCleared).await;
    assert_eq!(app.profile(), agent::config::DEFAULT_PROFILE);
}

#[test]
fn agent_disconnect_settles_stream_and_discards_unrunnable_queue() {
    let mut app = test_app();
    app.start_stream();
    app.append_text("partial answer");
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "queued".to_string(),
            images: Vec::new(),
        });

    settle_agent_gone(&mut app);

    assert!(!app.turn.is_streaming);
    assert!(app.turn.pending_user_msgs.is_empty());
    // The §9.10 problem row: title, what to do, and the key out.
    let Some(block @ TurnBlock::AgentGone) = app.conversation.transcript.pending_blocks.last()
    else {
        panic!("{:?}", app.conversation.transcript.pending_blocks);
    };
    assert_eq!(
        rendered(block),
        [
            "  ✗ The agent stopped unexpectedly",
            "    Exit and restart lulu.",
            "    /exit quit",
        ]
    );
}

/// A call whose block left the active area before its end (a text delta
/// opened a block of its own) stays live, running, while the text
/// streams (§7), and is printed once when it settles, in its
/// `ToolStart`'s words: never a running row and then a settled one.
#[tokio::test]
async fn a_tool_end_after_a_text_delta_prints_its_step_once_settled() {
    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);
    let args = serde_json::json!({ "path": "src/lib.rs" });
    apply_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "read".to_string(),
            label: crate::registration::label_of("read", &args),
            args: args.clone(),
            call_id: "c1".to_string(),
        },
    )
    .await;
    printed.extend(flush(&mut app));
    apply_agent_event(&mut app, text_delta("Reading it now.\n\n")).await;
    printed.extend(flush(&mut app));
    let running: Vec<String> = live(&app)
        .into_iter()
        .filter(|row| row.contains("Read    src/lib.rs"))
        .collect();
    assert_eq!(running.len(), 1, "the step is live: {:?}", live(&app));
    assert!(
        !printed.iter().any(|row| row.contains("src/lib.rs")),
        "nothing of the step is printed while it runs: {printed:?}"
    );

    apply_agent_event(
        &mut app,
        AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"ok","data":{"lines":3}}"#.to_string(),
            held: None,
        },
    )
    .await;
    printed.extend(flush(&mut app));
    // A settled read waits in the live area while the run may fold more
    // reads into it (§9.6); the turn's end releases it.
    apply_agent_event(
        &mut app,
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
    )
    .await;
    apply_agent_event(&mut app, AgentEvent::TurnIdle).await;
    printed.extend(flush(&mut app));

    let steps: Vec<&String> = printed
        .iter()
        .filter(|row| row.contains("Read    src/lib.rs"))
        .collect();
    assert_eq!(steps.len(), 1, "printed once: {printed:?}");
    assert!(
        steps[0].starts_with("  ✓ Read    src/lib.rs"),
        "{}",
        steps[0]
    );
    assert!(
        !live(&app).iter().any(|row| row.contains("src/lib.rs")),
        "{:?}",
        live(&app)
    );
    assert!(
        app.conversation.transcript.started_calls().next().is_none(),
        "the call is settled"
    );
}

/// Two calls running at once: the first stays live while the second
/// starts, and each is printed once, settled.
#[tokio::test]
async fn steps_in_parallel_are_each_printed_once() {
    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);
    for (call_id, command) in [("c1", "make one"), ("c2", "make two")] {
        let args = serde_json::json!({ "command": command });
        apply_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                name: "bash".to_string(),
                label: crate::registration::label_of("bash", &args),
                args,
                call_id: call_id.to_string(),
            },
        )
        .await;
        printed.extend(flush(&mut app));
    }
    for call_id in ["c1", "c2"] {
        apply_agent_event(
            &mut app,
            AgentEvent::ToolEnd {
                call_id: call_id.to_string(),
                result: r#"{"code":"ok","summary":"done"}"#.to_string(),
                held: None,
            },
        )
        .await;
        printed.extend(flush(&mut app));
    }
    for command in ["make one", "make two"] {
        let rows: Vec<&String> = printed.iter().filter(|row| row.contains(command)).collect();
        assert_eq!(rows.len(), 1, "{command} printed once: {printed:?}");
        assert!(rows[0].starts_with("  ✓ Run"), "{}", rows[0]);
    }
}

/// The TUI owns its session id: a save under another id leaves it.
#[tokio::test]
async fn a_save_under_another_id_never_moves_the_tui() {
    let mut app = test_app();
    app.session_id = Some("mine".to_string());
    apply_agent_event(
        &mut app,
        AgentEvent::SessionSaved {
            session_id: "theirs".to_string(),
        },
    )
    .await;
    assert_eq!(app.session_id.as_deref(), Some("mine"));
}

#[tokio::test]
async fn a_rejected_draft_collapses_printed_and_live_text_into_one_row() {
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::Text {
        text: "An earlier answer.".to_string(),
    });
    app.push_transcript_cell(TurnBlock::UserBar {
        text: "count them".to_string(),
        verb_len: None,
    });
    app.start_stream();
    apply_agent_event(&mut app, text_delta("There are 12.\n\nAll in ")).await;
    // The first paragraph is printed and peeled into the transcript.
    let _ = crate::scrollback::pending_lines(&mut app, 80);
    assert_eq!(app.conversation.transcript.transcript_cells.len(), 3);
    apply_agent_event(&mut app, text_delta("src.")).await;

    apply_agent_event(&mut app, draft_rejected()).await;

    let blocks: Vec<&TurnBlock> = app
        .conversation
        .transcript
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .collect();
    assert!(
        matches!(
            blocks.as_slice(),
            [
                TurnBlock::Text { text: earlier },
                TurnBlock::UserBar { .. },
                TurnBlock::RejectedDraft { text, capability, reason, .. },
            ] if earlier == "An earlier answer."
                && text == "There are 12.\n\nAll in src."
                && capability == "grounding"
                && reason.starts_with("unsupported claim")
        ),
        "{blocks:?}"
    );
    assert!(app.conversation.transcript.pending_blocks.is_empty());
    assert!(app.conversation.transcript.active_block.is_none());
    assert!(
        app.conversation
            .transcript
            .reply_so_far
            .last_response
            .is_empty(),
        "/copy must not hold the draft"
    );
    assert!(
        app.conversation.reflow.pending_until().is_some(),
        "printed draft rows are replaced by a reflow"
    );

    apply_agent_event(&mut app, text_delta("There are 3.")).await;
    assert!(matches!(
        &app.conversation.transcript.active_block,
        Some(TurnBlock::Text { text }) if text == "There are 3."
    ));
    assert_eq!(
        app.conversation.transcript.reply_so_far.last_response,
        "There are 3."
    );

    // `ctrl+o` shows the draft: the rejected draft is the last step.
    assert!(app.open_detail());
    let (_, count) = app.detail_content().unwrap();
    assert_eq!(count, 1);
    let copied = app.detail_text().unwrap();
    assert!(copied.contains("All in src."), "{copied:?}");
}

/// A question closes the detail view (§9.15): the card waits in the live
/// area, which the full-screen view would hide.
#[tokio::test]
async fn an_approval_closes_the_detail_view() {
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::Thinking {
        text: "why".to_string(),
        elapsed_ms: Some(1),
    });
    assert!(app.open_detail());
    apply_agent_event(
        &mut app,
        AgentEvent::ApprovalRequest {
            approval_id: 3,
            call_id: "c".to_string(),
            tool_name: "bash".to_string(),
            label: agent::capabilities_core::tool_label(
                "bash",
                &serde_json::json!({ "command": "cargo test" }),
            ),
            args: serde_json::json!({ "command": "cargo test" }),
            session_rule: None,
            findings: Vec::new(),
        },
    )
    .await;
    assert!(app.detail.is_none());
    assert!(app.turn.approval_prompt.is_some());
}
