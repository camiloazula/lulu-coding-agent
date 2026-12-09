//! Agent event handler: feeds the turn's events to the transcript
//! (`agent::turn`, which holds every rule of what a turn is) and keeps the
//! TUI's own state beside it: the question card, the session, the settings.

use agent::AgentEvent;

use crate::app::App;
use crate::keymap::Redo;

pub(crate) async fn handle_agent_event(app: &mut App, ev: AgentEvent) {
    if app.turn.suppress_agent_events_until_session_cleared {
        match ev {
            AgentEvent::SessionCleared => {
                app.turn.suppress_agent_events_until_session_cleared = false;
                app.finish_stream();
                app.session_id = None;
                app.reset_session_settings();
            }
            AgentEvent::SlashCommandsUpdated { commands } => {
                app.settings.slash_commands = commands;
            }
            _ => {}
        }
        return;
    }

    // What a turn is, block by block, is the transcript's: the TUI takes what
    // it settles and draws it.
    let applied = app.conversation.transcript.apply(&ev);
    if let Some((phase, at)) = applied.phase {
        app.turn.phase = phase;
        app.turn.phase_at = at;
    }
    if let Some(tokens) = applied.out_tokens {
        app.turn.stream_out_tokens = tokens;
    }
    // A rejected draft or a repeating reply reached text already printed.
    if applied.reprint {
        app.conversation.reflow.schedule(None);
    }
    if let Some(redo) = applied.redo {
        app.turn.redo = redo.map(Redo::from);
    }
    if applied.finished {
        app.finish_stream();
    }

    match ev {
        // The meter follows the conversation, not one turn (§9.3).
        AgentEvent::ContextUsage {
            used_tokens,
            window_tokens,
            ..
        } => {
            app.turn.context_used_tokens = used_tokens;
            app.turn.context_window_tokens = window_tokens;
        }
        AgentEvent::SlashCommandsUpdated { commands } => {
            app.settings.slash_commands = commands;
            app.composer.palette_idx = 0;
        }
        // The TUI owns which session it talks to: a save under another id
        // (the agent never sends one) is reported, never followed.
        AgentEvent::SessionSaved { session_id } => {
            if app.session_id.as_deref() != Some(session_id.as_str()) {
                tracing::warn!(
                    saved = %session_id,
                    current = ?app.session_id,
                    "the agent saved a session the TUI is not talking to"
                );
            }
        }
        AgentEvent::SessionCleared => {
            app.session_id = None;
            app.reset_session_settings();
        }
        // A live setting the agent applied, possibly mid-turn: the status
        // bar shows the current session's mode from here.
        AgentEvent::SessionSettingChanged {
            session_id,
            name,
            value,
            ..
        } => app.session_setting_changed(&session_id, &name, &value),
        // A new default reached the agent and the session kept what it ran
        // at: the status row keeps showing that, as if the session chose it.
        // An effort or thinking kept for another provider is not shown.
        AgentEvent::SessionSettingKept {
            session_id,
            name,
            value,
            provider,
        } => {
            let shown = app.settings.model.as_ref().map(|model| &model.provider);
            if provider.is_none() || provider.as_ref() == shown {
                app.session_setting_changed(&session_id, &name, &value);
            }
        }

        // Interactive approval request. Stash the prompt on App; the TUI
        // draws it as the question card (design spec §9.11) and the key
        // handler fires back an AgentOp::ApprovalResponse once it is answered.
        AgentEvent::ApprovalRequest {
            approval_id,
            tool_name,
            args,
            // The card names the call as its step row does, by the
            // arguments that would run: the request says it itself, so a
            // rewrite still on its way cannot leave the title stale.
            label,
            session_rule,
            findings,
            call_id,
        } => {
            // The card waits in the live area: a full-screen detail view
            // would hide it (§9.15).
            app.detail = None;
            let prompt = crate::app::ApprovalPrompt::new(
                approval_id,
                tool_name,
                args,
                session_rule,
                &app.composer.fp_root,
            )
            .with_label(label);
            app.turn.approval_prompt = Some(prompt.with_findings(findings).with_call_id(call_id));
        }
        // The rest is the turn's, and the transcript took it.
        _ => {}
    }
}

/// Settle the UI when the agent task exits without a terminal event. The run
/// loop disables the closed receiver after calling this once, so the user sees
/// one typed failure instead of an endless Working row (or a hot loop on
/// `recv() -> None`).
pub(crate) fn handle_agent_disconnect(app: &mut App) {
    app.conversation.transcript.agent_gone();
    app.turn.suppress_agent_events_until_session_cleared = false;
    app.turn.approval_prompt = None;
    app.turn.redo = None;
    app.turn.pending_user_msgs.clear();
    app.finish_stream();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn::{ToolStatus, TurnBlock};
    use agent::AgentErrorSource;
    use std::sync::Arc;

    fn test_app() -> App {
        App::new(
            Some(agent::ModelRef::new(
                agent::ProviderName::openai(),
                "test-model",
            )),
            Arc::new(agent::Config::default()),
            Arc::new(agent::Config::default()),
            None,
            Vec::new(),
        )
    }

    /// An approval request opens the question card, which offers the
    /// session choice exactly when the request names a rule, in its words.
    #[tokio::test]
    async fn an_approval_request_opens_the_card_with_the_offered_rule() {
        use crate::app::question::Choice;
        for (session_rule, choices) in [
            (
                Some("cargo test".to_string()),
                vec![Choice::AllowOnce, Choice::AllowForSession, Choice::Deny],
            ),
            (None, vec![Choice::AllowOnce, Choice::Deny]),
        ] {
            let mut app = test_app();
            app.start_stream();
            handle_agent_event(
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
        handle_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                name: "describe_image".to_string(),
                label: label.clone(),
                args: args.clone(),
                call_id: "c1".to_string(),
            },
        )
        .await;
        let Some(TurnBlock::ToolCall { label: shown, .. }) =
            &app.conversation.transcript.active_block
        else {
            panic!("the step is live");
        };
        assert_eq!(shown, &label);
        assert_eq!(label.text(), "Describe shot.png");
        handle_agent_event(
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
        handle_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                name: "bash".to_string(),
                label: crate::registration::label_of("bash", &args),
                args: args.clone(),
                call_id: "c1".to_string(),
            },
        )
        .await;
        handle_agent_event(
            &mut app,
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: r#"{"code":"truncated","summary":"exit=0: 1","data":{"exit":0,"output":"1\n…[9000 chars omitted]…\n6000","truncated":true,"total_bytes":25000}}"#
                    .to_string(),
                held: None,
            },
        )
        .await;
        handle_agent_event(
            &mut app,
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
        )
        .await;
        handle_agent_event(&mut app, AgentEvent::TurnIdle).await;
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

        handle_agent_event(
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

        handle_agent_event(&mut app, AgentEvent::TurnIdle).await;
        assert!(!app.turn.is_streaming);
    }

    /// The message the person sent opens the turn the transcript lists, and
    /// it is the first block the TUI prints for it.
    #[tokio::test]
    async fn a_message_opens_the_turn_the_transcript_lists() {
        let mut app = test_app();
        app.start_turn("map the shell card code".to_string(), None);
        handle_agent_event(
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
            handle_agent_event(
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

        handle_agent_event(
            &mut app,
            AgentEvent::TextDelta {
                data: "old answer".to_string(),
            },
        )
        .await;
        handle_agent_event(
            &mut app,
            AgentEvent::Done {
                input_tokens: 10,
                output_tokens: 5,
            },
        )
        .await;
        handle_agent_event(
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

        handle_agent_event(&mut app, AgentEvent::SessionCleared).await;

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

        handle_agent_event(&mut app, changed("s-1", "bypass")).await;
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

        handle_agent_event(&mut app, changed("s-2", "auto")).await;
        assert_eq!(app.permission_mode(), capability_permission::Mode::Bypass);

        handle_agent_event(&mut app, AgentEvent::SessionCleared).await;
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

        handle_agent_event(&mut app, changed("s-1", "xhigh")).await;
        assert_eq!(app.effort_level(), "xhigh");
        assert!(app.turn.is_streaming, "the turn keeps streaming");
        assert!(matches!(
            &app.conversation.transcript.active_block,
            Some(TurnBlock::Text { text }) if text == "partial"
        ));
        assert!(app.conversation.transcript.pending_blocks.is_empty());

        handle_agent_event(&mut app, changed("s-2", "none")).await;
        assert_eq!(app.effort_level(), "xhigh", "another session's");

        handle_agent_event(&mut app, AgentEvent::SessionCleared).await;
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

        handle_agent_event(&mut app, changed("s-1", "claude")).await;
        assert_eq!(app.profile(), agent::config::Profile::Claude);
        assert!(app.turn.is_streaming, "the turn keeps streaming");
        assert!(matches!(
            &app.conversation.transcript.active_block,
            Some(TurnBlock::Text { text }) if text == "partial"
        ));
        assert!(app.conversation.transcript.pending_blocks.is_empty());

        handle_agent_event(&mut app, changed("s-2", "agents")).await;
        assert_eq!(
            app.profile(),
            agent::config::Profile::Claude,
            "another session's"
        );

        handle_agent_event(&mut app, AgentEvent::SessionCleared).await;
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

        handle_agent_disconnect(&mut app);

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
        handle_agent_event(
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
        handle_agent_event(&mut app, text_delta("Reading it now.\n\n")).await;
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

        handle_agent_event(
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
        handle_agent_event(
            &mut app,
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
        )
        .await;
        handle_agent_event(&mut app, AgentEvent::TurnIdle).await;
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
            handle_agent_event(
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
            handle_agent_event(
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
        handle_agent_event(
            &mut app,
            AgentEvent::SessionSaved {
                session_id: "theirs".to_string(),
            },
        )
        .await;
        assert_eq!(app.session_id.as_deref(), Some("mine"));
    }

    fn text_delta(data: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            data: data.to_string(),
        }
    }

    fn draft_rejected() -> AgentEvent {
        AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported claim\nquote the search".to_string(),
            draft_solid_bytes: None,
        }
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
        handle_agent_event(&mut app, text_delta("There are 12.\n\nAll in ")).await;
        // The first paragraph is printed and peeled into the transcript.
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        assert_eq!(app.conversation.transcript.transcript_cells.len(), 3);
        handle_agent_event(&mut app, text_delta("src.")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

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
            app.conversation.transcript.last_response.is_empty(),
            "/copy must not hold the draft"
        );
        assert!(
            app.conversation.reflow.pending_until().is_some(),
            "printed draft rows are replaced by a reflow"
        );

        handle_agent_event(&mut app, text_delta("There are 3.")).await;
        assert!(matches!(
            &app.conversation.transcript.active_block,
            Some(TurnBlock::Text { text }) if text == "There are 3."
        ));
        assert_eq!(app.conversation.transcript.last_response, "There are 3.");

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
        handle_agent_event(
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

    /// The rows `block` prints, as text.
    fn rendered(block: &TurnBlock) -> Vec<String> {
        crate::turn::render::block_to_lines(block, 100)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    /// The problem block a turn ended on (§9.10), drawn, and the way forward
    /// the transcript offers (`enter` on the empty input). Which problem a
    /// turn ends on, and what it offers, is the transcript's rule
    /// (`agent::turn`); here are its words and the key it sets.
    #[tokio::test]
    async fn a_turn_that_ends_on_a_problem_draws_it_and_sets_its_key() {
        let incomplete = |recovery_spent| AgentEvent::TurnIncomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: "Let me read the remaining crates:".to_string(),
                recovery_spent,
            },
        };
        let error = |source, message: &str| AgentEvent::Error {
            message: message.to_string(),
            source,
        };
        let cases = [
            (
                incomplete(false),
                Some(Redo::Resume),
                vec![
                    "  ▲ Stopped before finishing",
                    "    It said \"Let me read the remaining crates:\" but made no tool call.",
                ],
            ),
            (
                incomplete(true),
                None,
                vec![
                    "  ▲ Stopped again before finishing",
                    "    /retry start over  ·  /model try another model",
                ],
            ),
            (
                error(AgentErrorSource::OutOfMemory, "Model does not fit"),
                Some(Redo::TryAgain),
                vec![],
            ),
            (
                error(AgentErrorSource::Run, "model: request: connection refused"),
                Some(Redo::TryAgain),
                vec![],
            ),
            // `/retry` with nothing to retry fails in the session layer:
            // `enter` would fail the same way, so no key is offered.
            (
                error(AgentErrorSource::Agent, "Nothing to retry."),
                None,
                vec![],
            ),
            (error(AgentErrorSource::Cancel, "Cancelled"), None, vec![]),
        ];
        for (event, redo, expected) in cases {
            let mut app = test_app();
            app.start_stream();
            app.conversation.transcript.live.began =
                std::time::Instant::now().checked_sub(std::time::Duration::from_secs(12));
            handle_agent_event(&mut app, event).await;
            let block = app
                .conversation
                .transcript
                .pending_blocks
                .iter()
                .find(|block| {
                    matches!(
                        block,
                        TurnBlock::Incomplete { .. }
                            | TurnBlock::Failed { .. }
                            | TurnBlock::Cancelled { .. }
                    )
                })
                .expect("the problem");
            let rows = rendered(block);
            for row in &expected {
                assert!(
                    rows.iter().any(|shown| shown.trim_end() == *row),
                    "{rows:?}"
                );
            }
            if redo.is_none() && expected.is_empty() {
                assert!(
                    rows.iter().all(|row| !row.contains("enter")),
                    "no enter key: {rows:?}"
                );
            }
            assert_eq!(app.turn.redo, redo, "{rows:?}");
            // The next turn answers the problem.
            app.start_stream();
            assert_eq!(app.turn.redo, None);
        }
        let mut stopped = test_app();
        stopped.start_stream();
        stopped.conversation.transcript.live.began =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(12));
        handle_agent_event(&mut stopped, error(AgentErrorSource::Cancel, "Cancelled")).await;
        let [block] = stopped.conversation.transcript.pending_blocks.as_slice() else {
            panic!("{:?}", stopped.conversation.transcript.pending_blocks);
        };
        assert_eq!(rendered(block), ["  ⊘ Stopped by you after 12s"]);
    }

    // ── assistant text streams live (design spec §9.8) ──

    fn row_texts(lines: &[ratatui::text::Line<'_>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    /// What the live area draws above the live line.
    fn live(app: &App) -> Vec<String> {
        row_texts(&crate::tui::active::active_lines(app, 80))
    }

    /// What one run-loop flush prints into scrollback.
    fn flush(app: &mut App) -> Vec<String> {
        let lines = crate::scrollback::pending_lines(app, 80);
        row_texts(&crate::scrollback::wrap_rows(lines, 80))
    }

    /// Text shows in the live area as it arrives, before its block closes;
    /// a block is printed when it closes, and leaves the live area as it is.
    #[tokio::test]
    async fn text_is_drawn_live_before_its_block_closes() {
        let mut app = test_app();
        app.start_stream();
        let mut printed = flush(&mut app);

        handle_agent_event(&mut app, text_delta("The answer is")).await;
        printed.extend(flush(&mut app));
        assert_eq!(live(&app), ["  The answer is"]);
        assert!(printed.is_empty(), "nothing closed yet: {printed:?}");

        handle_agent_event(&mut app, text_delta(" **42**.\n\n- one\n- tw")).await;
        printed.extend(flush(&mut app));
        assert_eq!(printed, ["  The answer is 42.", ""]);
        assert_eq!(
            live(&app),
            ["    • one", "    • tw"],
            "the next block, live"
        );

        handle_agent_event(
            &mut app,
            AgentEvent::Done {
                input_tokens: 1,
                output_tokens: 1,
            },
        )
        .await;
        printed.extend(flush(&mut app));
        assert!(live(&app).is_empty(), "{:?}", live(&app));
        assert_eq!(
            printed[..4],
            ["  The answer is 42.", "", "    • one", "    • tw"],
            "{printed:?}"
        );
        for row in ["  The answer is 42.", "    • one", "    • tw"] {
            assert_eq!(
                printed.iter().filter(|printed| *printed == row).count(),
                1,
                "{row:?} printed once: {printed:?}"
            );
        }
    }

    /// Streamed a character at a time, with a flush after each, an answer
    /// prints exactly the rows it prints when it arrives whole: at every
    /// step what is printed is a prefix of that, so no row is printed twice,
    /// and the block being written is always on screen, a fenced code block
    /// included.
    #[tokio::test]
    async fn text_streamed_a_character_at_a_time_prints_every_row_once() {
        const ANSWER: &str = "First, some `code` and *emphasis*.\n\n\
            ```rust\nfn main() {}\n\nlet x = 1;\n```\n\n\
            | a | b |\n|---|---|\n| 1 | 2 |\n\n\
            Last line.";
        let mut whole = test_app();
        whole
            .conversation
            .transcript
            .pending_blocks
            .push(TurnBlock::Text {
                text: ANSWER.to_string(),
            });
        let expected = flush(&mut whole);

        let mut app = test_app();
        app.start_stream();
        let mut printed = flush(&mut app);
        let mut streamed = String::new();
        for ch in ANSWER.chars() {
            streamed.push(ch);
            handle_agent_event(&mut app, text_delta(&ch.to_string())).await;
            printed.extend(flush(&mut app));
            assert!(
                expected.starts_with(&printed),
                "after {streamed:?}: printed {printed:?}, expected {expected:?}"
            );
            if streamed.ends_with("fn main") {
                assert!(
                    live(&app).iter().any(|row| row.contains("fn main")),
                    "the open fence is live: {:?}",
                    live(&app)
                );
            }
            if !ch.is_whitespace() {
                assert!(!live(&app).is_empty(), "after {streamed:?}: nothing live");
            }
        }
        app.flush_active();
        printed.extend(flush(&mut app));
        assert_eq!(printed, expected);
    }

    /// A draft streamed live and then rejected leaves the live area for its
    /// one `↻` row; its words are never printed.
    #[tokio::test]
    async fn a_rejected_draft_leaves_the_live_area_unprinted() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("There are 12 crates")).await;
        let mut printed = flush(&mut app);
        assert_eq!(live(&app), ["  There are 12 crates"]);

        handle_agent_event(&mut app, draft_rejected()).await;
        printed.extend(flush(&mut app));
        assert!(live(&app).is_empty(), "{:?}", live(&app));
        assert_eq!(
            printed,
            ["  ↻ Draft rejected by grounding: unsupported claim  ▸"]
        );

        handle_agent_event(&mut app, text_delta("There are 3.")).await;
        printed.extend(flush(&mut app));
        assert_eq!(live(&app), ["  There are 3."]);
        assert!(!printed.iter().any(|row| row.contains("12 crates")));
    }

    fn start_bash(call_id: &str) -> AgentEvent {
        let args = serde_json::json!({ "command": "echo hi" });
        AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: agent::capabilities_core::tool_label("bash", &args),
            args,
            call_id: call_id.to_string(),
        }
    }

    fn ask_bash(call_id: &str) -> AgentEvent {
        AgentEvent::ApprovalRequest {
            approval_id: 7,
            call_id: call_id.to_string(),
            tool_name: "bash".to_string(),
            label: agent::capabilities_core::tool_label(
                "bash",
                &serde_json::json!({ "command": "echo hi" }),
            ),
            args: serde_json::json!({ "command": "echo hi" }),
            session_rule: None,
            findings: Vec::new(),
        }
    }

    fn stopped() -> AgentEvent {
        AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            message: "Cancelled".to_string(),
        }
    }

    /// The steps the turn left: each call's status and the words under it.
    fn steps(app: &App) -> Vec<(String, ToolStatus, Option<String>)> {
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .chain(app.conversation.transcript.active_block.iter())
            .chain(app.conversation.transcript.running_steps.iter())
            .filter_map(|block| match block {
                TurnBlock::ToolCall {
                    call_id,
                    status,
                    result,
                    ..
                } => Some((call_id.clone(), *status, result.clone())),
                _ => None,
            })
            .collect()
    }

    /// A deny settles the call's step at once, whether its start arrived
    /// before the permission request or after it (the start travels apart
    /// from the request): one failed step that says why, none running,
    /// whatever arrives for it after the deny.
    #[tokio::test]
    async fn a_denied_call_settles_in_either_order() {
        for start_first in [true, false] {
            let mut app = test_app();
            app.start_stream();
            if start_first {
                handle_agent_event(&mut app, start_bash("c1")).await;
            }
            handle_agent_event(&mut app, ask_bash("c1")).await;
            let action = crate::events::keys::handle_key(
                &mut app,
                crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Esc),
            );
            assert!(
                matches!(
                    action,
                    crate::events::keys::KeyAction::RespondApproval { .. }
                ),
                "esc on the card denies"
            );
            if !start_first {
                handle_agent_event(&mut app, start_bash("c1")).await;
            }
            handle_agent_event(
                &mut app,
                AgentEvent::ToolEnd {
                    call_id: "c1".to_string(),
                    result: r#"{"code":"error","error":"denied"}"#.to_string(),
                    held: None,
                },
            )
            .await;
            handle_agent_event(&mut app, stopped()).await;
            handle_agent_event(&mut app, AgentEvent::TurnIdle).await;

            let steps = steps(&app);
            assert_eq!(steps.len(), 1, "start first: {start_first}: {steps:?}");
            assert_eq!(steps[0].1, ToolStatus::Error);
            assert_eq!(
                steps[0].2.as_deref(),
                Some(agent::present::unfinished_step(agent::present::STEP_DENIED).as_str())
            );
        }
    }

    // ── the live area says what the turn does now (design spec §7, §9.5, §9.6) ──

    fn thinking(data: &str) -> AgentEvent {
        AgentEvent::ThinkingDelta {
            data: data.to_string(),
        }
    }

    fn calling(verb: Option<&str>) -> AgentEvent {
        AgentEvent::ToolCalling {
            verb: verb.map(str::to_string),
        }
    }

    /// Reasoning shows its last rows live under `✻ Thinking…`; blank lines
    /// are not rows. Settled, only the `✻ Thought for` row is printed, never
    /// the reasoning itself.
    #[tokio::test]
    async fn the_reasoning_shows_its_last_rows_live_and_prints_none() {
        let mut app = test_app();
        app.start_stream();
        let mut printed = flush(&mut app);
        handle_agent_event(
            &mut app,
            thinking(
                "First I read the file.\n\nThen the test.\nThe test fails on line 4.\nSo the fix",
            ),
        )
        .await;
        printed.extend(flush(&mut app));
        assert_eq!(
            live(&app),
            [
                "  ✻ Thinking…",
                "    Then the test.",
                "    The test fails on line 4.",
                "    So the fix",
            ]
        );
        assert!(printed.is_empty(), "nothing settled yet: {printed:?}");
        assert_eq!(app.turn.phase.label(), "Thinking");

        handle_agent_event(&mut app, text_delta("Done.")).await;
        printed.extend(flush(&mut app));
        assert!(
            printed.iter().any(|row| row.contains("Thought for")),
            "{printed:?}"
        );
        assert!(
            printed.iter().all(|row| !row.contains("the fix")),
            "the reasoning is the detail view's: {printed:?}"
        );
    }

    /// While the model writes a call to one of lulu's own tools, the live
    /// area shows its pending row under what came before it, which settles
    /// at once (a thought included); the step's own row takes its place at
    /// `ToolStart`, and only that one is printed.
    #[tokio::test]
    async fn a_call_being_written_shows_a_pending_row_until_it_starts() {
        let mut app = test_app();
        app.start_stream();
        let mut printed = flush(&mut app);
        handle_agent_event(&mut app, thinking("I should run it.")).await;
        handle_agent_event(&mut app, calling(Some("Run"))).await;
        printed.extend(flush(&mut app));
        assert!(
            printed.iter().any(|row| row.contains("Thought for")),
            "the thought settles as the call begins: {printed:?}"
        );
        let rows = live(&app);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].starts_with("  ⊙ Run"), "{rows:?}");
        assert!(rows[0].contains('…'), "{rows:?}");
        assert!(rows[0].ends_with("writing 0s"), "{rows:?}");
        assert_eq!(app.turn.phase.label(), "Calling");

        handle_agent_event(&mut app, start_bash("c1")).await;
        let rows = live(&app);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains("echo hi"), "{rows:?}");
        assert!(!rows[0].contains("writing"), "{rows:?}");
        assert_eq!(app.turn.phase.label(), "Running");
        assert!(
            flush(&mut app).iter().all(|row| !row.contains('…')),
            "a pending row is never printed"
        );
    }

    fn quiet(quiet_ms: Option<u64>) -> AgentEvent {
        AgentEvent::StreamQuiet { quiet_ms }
    }

    /// A stream that goes quiet after it began to answer shows a row of its
    /// own under what was written: `Call`, what may be going on, and how long
    /// it has been quiet. Output coming again takes it away; it is never
    /// printed; and the read before the first output shows none (#889).
    #[tokio::test]
    async fn a_quiet_stream_shows_its_row_until_output_comes_again() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, quiet(Some(30_000))).await;
        assert!(
            live(&app).is_empty(),
            "the engine reads the request: {:?}",
            live(&app)
        );
        assert_eq!(app.turn.phase.label(), "Reading");

        handle_agent_event(&mut app, text_delta("I will run it")).await;
        handle_agent_event(&mut app, quiet(Some(14_000))).await;
        let rows = live(&app);
        let row = rows.last().expect("the quiet row");
        assert!(row.starts_with("  ⊙ Call"), "{rows:?}");
        assert!(row.contains(agent::present::QUIET_CALL), "{rows:?}");
        assert!(row.ends_with("14s"), "{rows:?}");
        assert_eq!(app.turn.phase.label(), "Calling");
        assert!(
            flush(&mut app).iter().all(|row| !row.contains("Call ")),
            "a quiet row is never printed"
        );

        handle_agent_event(&mut app, quiet(None)).await;
        handle_agent_event(&mut app, text_delta(" now")).await;
        assert!(
            live(&app).iter().all(|row| !row.contains("no output yet")),
            "{:?}",
            live(&app)
        );
        assert_eq!(app.turn.phase.label(), "Writing");
    }

    /// On a narrow screen the words are cut with `…` first; short of room for
    /// even a stub of them the time goes, as a step's meta does.
    #[test]
    fn the_quiet_row_is_cut_to_a_narrow_screen() {
        let row = |width| {
            row_texts(&crate::turn::render::pending_quiet_lines(14_000, width))
                .pop()
                .unwrap_or_default()
        };
        assert!(row(80).contains(agent::present::QUIET_CALL), "{}", row(80));
        assert!(row(80).ends_with("14s"));
        let narrow = row(40);
        assert!(narrow.contains('…') && narrow.ends_with("14s"), "{narrow}");
        let tiny = row(24);
        assert!(tiny.contains('…') && !tiny.contains("14s"), "{tiny}");
        assert!(tiny.chars().count() <= 24, "{tiny}");
    }

    /// The question about a rewritten call can come before the rewrite does:
    /// the card's title and the step it waits on name the call by the
    /// arguments that would run, which the question carries itself.
    #[tokio::test]
    async fn a_question_that_overtakes_a_rewrite_shows_the_arguments_that_run() {
        let mut app = test_app();
        app.start_stream();
        let model_args = serde_json::json!({ "path": "notes.txt", "content": "todo" });
        let run_args = serde_json::json!({ "path": "docs/notes.txt", "content": "todo" });
        handle_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                name: "write".to_string(),
                label: agent::capabilities_core::tool_label("write", &model_args),
                args: model_args,
                call_id: "w1".to_string(),
            },
        )
        .await;
        handle_agent_event(
            &mut app,
            AgentEvent::ApprovalRequest {
                approval_id: 4,
                tool_name: "write".to_string(),
                label: agent::capabilities_core::tool_label("write", &run_args),
                args: run_args,
                call_id: "w1".to_string(),
                session_rule: None,
                findings: Vec::new(),
            },
        )
        .await;
        let prompt = app.turn.approval_prompt.as_ref().expect("the card");
        let title = prompt.label.text();
        assert!(title.contains("docs/notes.txt"), "{title}");
        let drawn = live(&app).join("\n");
        assert!(drawn.contains("docs/notes.txt"), "{drawn}");
    }

    /// A gate (a plugin's) that rewrote a call's arguments: the step the live
    /// area draws, and the one printed once it settles, name the call by the
    /// arguments that run, never by the model's.
    #[tokio::test]
    async fn a_rewritten_step_is_drawn_and_printed_with_the_arguments_that_run() {
        let mut app = test_app();
        app.start_stream();
        let model_args = serde_json::json!({ "path": "notes.txt", "content": "todo" });
        let run_args = serde_json::json!({ "path": "docs/notes.txt", "content": "todo" });
        handle_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                name: "write".to_string(),
                label: agent::capabilities_core::tool_label("write", &model_args),
                args: model_args,
                call_id: "w1".to_string(),
            },
        )
        .await;
        let before = live(&app).join("\n");
        assert!(before.contains("notes.txt"), "{before}");
        assert!(!before.contains("docs/notes.txt"), "{before}");

        handle_agent_event(
            &mut app,
            AgentEvent::ToolArgsRewritten {
                call_id: "w1".to_string(),
                label: agent::capabilities_core::tool_label("write", &run_args),
                args: run_args,
            },
        )
        .await;
        let drawn = live(&app).join("\n");
        assert!(drawn.contains("docs/notes.txt"), "{drawn}");

        handle_agent_event(
            &mut app,
            AgentEvent::ToolEnd {
                call_id: "w1".to_string(),
                result: serde_json::json!({"code": "ok", "data": {}}).to_string(),
                held: None,
            },
        )
        .await;
        let printed = flush(&mut app).join("\n");
        assert!(printed.contains("docs/notes.txt"), "{printed}");
        assert!(
            !printed.replace("docs/notes.txt", "").contains("notes.txt"),
            "{printed}"
        );
    }

    /// A call the model writes to a tool lulu cannot name (an MCP tool, one
    /// that does not exist) has no pending row: the live line says
    /// `Calling`. One the run discards leaves nothing behind.
    #[tokio::test]
    async fn a_call_without_a_verb_or_never_run_leaves_no_row() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, calling(None)).await;
        assert!(live(&app).is_empty(), "{:?}", live(&app));
        assert_eq!(app.turn.phase.label(), "Calling");

        handle_agent_event(&mut app, calling(Some("Edit"))).await;
        assert_eq!(live(&app).len(), 1);
        handle_agent_event(&mut app, draft_rejected()).await;
        assert!(live(&app).is_empty(), "{:?}", live(&app));
        assert_eq!(app.turn.phase.label(), "Reading");
    }
}
