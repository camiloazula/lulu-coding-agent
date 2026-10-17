//! Agent event handler — extends the active block, finalises tool calls,
//! captures stats/errors/stalls.

use agent::{AgentErrorSource, AgentEvent};

use crate::app::{App, StartedTool};
use crate::keymap::Redo;
use crate::turn::{Failure, ToolStatus, TurnBlock};

/// The status glyph for a settled tool result: failure → [`ToolStatus::Error`],
/// otherwise [`ToolStatus::Done`]. The failure classification (both envelope
/// shapes, incl. the bare `{"error":…}` handler-`Err` form) is the shared
/// [`agent::capabilities_core::is_error_result`], so the TUI and the ACP frontend can't
/// drift on what counts as a failed tool.
fn tool_status_from_result(result: &str) -> ToolStatus {
    if agent::capabilities_core::is_error_result(result) {
        ToolStatus::Error
    } else {
        ToolStatus::Done
    }
}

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

    // What the turn does now (§7). A start or an end for a call settled
    // already (a deny, a stop) says nothing of it.
    let settled = matches!(
        &ev,
        AgentEvent::ToolStart { call_id, .. } | AgentEvent::ToolEnd { call_id, .. }
            if app.turn.settled_calls.contains(call_id)
    );
    if !settled {
        let tools_running = match &ev {
            AgentEvent::ToolEnd { call_id, .. } => {
                app.turn.started_tools.keys().any(|id| id != call_id)
            }
            _ => !app.turn.started_tools.is_empty(),
        };
        let next = app.turn.phase.clone().after(&ev, tools_running);
        app.set_phase(next);
    }

    match ev {
        // Stream deltas: extend the active block, or finalize the previous
        // one and open a fresh block of the correct kind. The boundary flush
        // is what makes earlier content visibly flow into scrollback as soon
        // as the model switches mode (e.g. thinking → text).
        AgentEvent::TextDelta { data } => app.append_text(&data),
        AgentEvent::ThinkingDelta { data } => app.append_thinking(&data),
        // The model began a call: what it wrote before is whole, a thought
        // included, and settles now rather than when the call is dispatched.
        // The call itself is drawn from the phase (the pending step row,
        // §9.6), never printed: the run may discard it.
        AgentEvent::ToolCalling { .. } => app.flush_active(),
        // The answer streamed so far was a draft a capability sent back:
        // fold it into one collapsed row before the retry streams.
        AgentEvent::DraftRejected {
            capability,
            reason,
            draft_solid_bytes,
        } => app.reject_draft(capability, reason, draft_solid_bytes),
        // The model stopped before finishing: the narration stays where it
        // streamed, and a `▲` problem state closes it where an answer would
        // be. Its `enter resume` works until the next turn starts, unless
        // this turn had already resumed one.
        AgentEvent::TurnIncomplete { ending } => {
            app.settle_running_steps(agent::present::STEP_NO_RESULT);
            app.flush_active();
            // `/copy` takes the last answer; the narration is not one.
            app.conversation.last_response.clear();
            app.conversation.copy_continues = false;
            app.turn.redo = (!ending.recovery_spent).then_some(Redo::Resume);
            app.conversation
                .pending_blocks
                .push(TurnBlock::Incomplete { ending });
        }

        // Tool calls are their own block — each settles as ToolEnd fires, so
        // the user sees steps land in real time. Reads and searches in a row
        // wait in the live area to fold into one row (`scrollback::fold`).
        AgentEvent::ToolStart {
            name,
            label,
            args,
            call_id,
        } => {
            // A call settled already (denied before its start arrived: the
            // start travels apart from the request) starts nothing.
            if app.turn.settled_calls.contains(&call_id) {
                return;
            }
            // A step still running (calls in parallel) stays live.
            app.park_running_step();
            app.flush_active();
            // The text before a call is no longer the start of an answer.
            app.conversation.copy_continues = false;
            app.turn.started_tools.insert(
                call_id.clone(),
                StartedTool {
                    name: name.clone(),
                    label: label.clone(),
                    args: args.clone(),
                    at: std::time::Instant::now(),
                },
            );
            app.conversation.active_block = Some(TurnBlock::ToolCall {
                call_id,
                name,
                label,
                args,
                status: ToolStatus::Running,
                result: None,
                elapsed_ms: None,
            });
        }
        AgentEvent::ToolEnd { call_id, result } => {
            // Its step settled already, from a deny or a stop.
            if app.turn.settled_calls.contains(&call_id) {
                return;
            }
            // What the call's `ToolStart` said, taken BEFORE borrowing
            // `active_block` mutably below.
            let started = app.turn.started_tools.remove(&call_id);
            let elapsed_ms = started
                .as_ref()
                .map(|tool| tool.at.elapsed().as_millis() as u64);
            // Most of the time the active block IS this tool call (serial
            // tool execution). Update + flush.
            let mut handled = false;
            if let Some(TurnBlock::ToolCall {
                call_id: cid,
                status,
                result: r,
                elapsed_ms: block_elapsed,
                ..
            }) = &mut app.conversation.active_block
            {
                if *cid == call_id {
                    *status = tool_status_from_result(&result);
                    *r = Some(result.clone());
                    *block_elapsed = elapsed_ms;
                    app.flush_active();
                    handled = true;
                }
            }
            // The call left the active block when text or reasoning opened
            // one of its own, and waits running in the live area: it settles
            // there and is printed once.
            if !handled {
                handled = app.settle_running_step(
                    &call_id,
                    tool_status_from_result(&result),
                    result.clone(),
                    elapsed_ms,
                );
            }
            // Otherwise it lands as a settled step of its own, in the words
            // its `ToolStart` gave it.
            if !handled {
                app.flush_active();
                if let Some(tool) = started {
                    app.conversation.pending_blocks.push(TurnBlock::ToolCall {
                        call_id,
                        name: tool.name,
                        label: tool.label,
                        args: tool.args,
                        status: tool_status_from_result(&result),
                        result: Some(result),
                        elapsed_ms,
                    });
                } else {
                    // An end with no start has no words to show.
                    tracing::warn!(%call_id, "a tool call ended that never started");
                }
            }
        }

        // Mid-stream cumulative token counts. The live line shows what the
        // model has written (`14s · 3.1k tokens`); what it reads is the
        // status line's meter, from `ContextUsage`. Providers that don't
        // ship incremental usage simply skip this and the count stays 0
        // until `Done`.
        AgentEvent::UsageUpdate { output_tokens, .. } => {
            app.turn.stream_out_tokens = output_tokens;
        }

        // Model-output boundary: flush the answer and append stats immediately,
        // but keep the agent busy state set until `TurnIdle` confirms trailing
        // persistence/history maintenance has settled.
        AgentEvent::Done {
            input_tokens,
            output_tokens,
        } => {
            // A step that lost its end settles above the footer.
            app.settle_running_steps(agent::present::STEP_NO_RESULT);
            app.flush_active();
            let elapsed = app
                .turn
                .stream_start
                .map_or(0, |s| s.elapsed().as_millis() as u64);
            if input_tokens > 0 || output_tokens > 0 || elapsed > 0 {
                app.conversation.pending_blocks.push(TurnBlock::Stats {
                    in_tok: input_tokens,
                    out_tok: output_tokens,
                    elapsed_ms: elapsed,
                });
            }
        }

        AgentEvent::TurnIdle => {
            app.finish_stream();
        }

        AgentEvent::Error { message, source } => {
            app.settle_running_steps(agent::present::STEP_STOPPED);
            app.flush_active();
            app.release_running_steps();
            // A user-initiated cancel arrives on this channel too, but it's not
            // a failure: it closes the turn with `⊘ Stopped by you after 12s`,
            // in place of the stats row, rather than an error or a system note.
            let failure = match source {
                AgentErrorSource::Cancel => {
                    let elapsed_ms = app
                        .turn
                        .stream_start
                        .map_or(0, |start| start.elapsed().as_millis() as u64);
                    app.conversation
                        .pending_blocks
                        .push(TurnBlock::Cancelled { elapsed_ms });
                    None
                }
                AgentErrorSource::Run => Some(Failure::Run),
                AgentErrorSource::OutOfMemory => Some(Failure::OutOfMemory),
                AgentErrorSource::Agent => Some(Failure::Session),
            };
            if let Some(failure) = failure {
                app.conversation
                    .pending_blocks
                    .push(TurnBlock::Failed { failure, message });
                // Only a failed run is worth running again: a session-layer
                // failure (nothing to retry, a conversation that will not
                // load) would fail the same way.
                app.turn.redo = failure.worth_retrying().then_some(Redo::TryAgain);
            }
            app.finish_stream();
        }

        // The turn compacts to make room for its next request: a notice
        // (§9.9); `Compacted` follows.
        AgentEvent::Compacting => {
            app.flush_active();
            crate::slash::sys_msg(app, agent::present::COMPACTING);
        }
        AgentEvent::Compacted { before, after, .. } => {
            app.flush_active();
            // Same outcome as a manual `/compact`, so the same notice (§9.9).
            crate::slash::sys_msg(app, agent::present::compacted(before, after));
        }
        // The server cut the conversation silently: a notice (§9.9).
        AgentEvent::PromptCut { expected, reported } => {
            app.flush_active();
            crate::slash::sys_msg(app, agent::present::prompt_cut(expected, reported));
        }
        // The model thought past its limit and was asked again without
        // thinking: a notice (§9.9).
        AgentEvent::ThinkingCut { thought, limit } => {
            app.flush_active();
            crate::slash::sys_msg(app, agent::present::thinking_cut(thought, limit));
        }
        // The reply began repeating itself and was stopped: a notice (§9.9).
        // What streamed of the loop is taken off the screen (the notice says it
        // was dropped, as a rejected draft's row stands for its text); the saved
        // reply ends before it, and so does what `/copy` holds.
        AgentEvent::RepeatCut { dropped, bytes } => {
            let held = &mut app.conversation.last_response;
            let mut kept = held.clone();
            agent::present::drop_tail(&mut kept, bytes);
            let looped = agent::present::solid_bytes(&held[kept.len()..]);
            *held = kept;
            if looped > 0 {
                app.collapse_tail(Some(looped), None);
            } else {
                app.flush_active();
            }
            crate::slash::sys_msg(app, agent::present::repeat_cut(dropped));
        }
        AgentEvent::ContextUsage {
            used_tokens,
            window_tokens,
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
        } => app.session_setting_changed(&session_id, &name, &value),

        // Interactive approval request. Stash the prompt on App; the TUI
        // draws it as the question card (design spec §9.11) and the key
        // handler fires back an AgentOp::ApprovalResponse once it is answered.
        AgentEvent::ApprovalRequest {
            approval_id,
            tool_name,
            args,
            session_rule,
            // `call_id` correlates the prompt with the step it gates, whose
            // label the card's title takes.
            call_id,
        } => {
            // The card waits in the live area: a full-screen detail view
            // would hide it (§9.15).
            app.detail = None;
            // The card names the call as its step row does: the label the
            // tool declared, from the `ToolStart` this request follows.
            let label = match &app.conversation.active_block {
                Some(TurnBlock::ToolCall {
                    call_id: shown,
                    label,
                    ..
                }) if *shown == call_id => Some(label.clone()),
                _ => None,
            };
            let mut prompt = crate::app::ApprovalPrompt::new(
                approval_id,
                tool_name,
                args,
                session_rule,
                &app.composer.fp_root,
            );
            if let Some(label) = label {
                prompt = prompt.with_label(label);
            }
            app.turn.approval_prompt = Some(prompt.with_call_id(call_id));
        }
    }
}

/// Settle the UI when the agent task exits without a terminal event. The run
/// loop disables the closed receiver after calling this once, so the user sees
/// one typed failure instead of an endless Working row (or a hot loop on
/// `recv() -> None`).
pub(crate) fn handle_agent_disconnect(app: &mut App) {
    app.settle_running_steps(agent::present::STEP_STOPPED);
    app.flush_active();
    app.turn.suppress_agent_events_until_session_cleared = false;
    app.turn.approval_prompt = None;
    app.turn.redo = None;
    app.turn.pending_user_msgs.clear();
    app.conversation.pending_blocks.push(TurnBlock::AgentGone);
    app.finish_stream();
}

#[cfg(test)]
mod tests {
    use super::*;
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
                    args: serde_json::json!({"command": "cargo test --lib"}),
                    call_id: "c1".to_string(),
                    session_rule: session_rule.clone(),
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
    /// the approval that follows it asks in the same words.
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
        let Some(TurnBlock::ToolCall { label: shown, .. }) = &app.conversation.active_block else {
            panic!("the step is live");
        };
        assert_eq!(shown, &label);
        assert_eq!(label.text(), "Describe shot.png");
        handle_agent_event(
            &mut app,
            AgentEvent::ApprovalRequest {
                approval_id: 3,
                tool_name: "describe_image".to_string(),
                args,
                call_id: "c1".to_string(),
                session_rule: None,
            },
        )
        .await;
        let prompt = app.turn.approval_prompt.as_ref().expect("the card");
        assert_eq!(prompt.title(), "Describe shot.png?");
    }

    #[test]
    fn tool_status_flags_both_error_envelope_shapes() {
        // Canonical ToolResponse failure.
        assert_eq!(
            tool_status_from_result(r#"{"code":"error","error":"boom"}"#),
            ToolStatus::Error,
        );
        // Bare {"error":...} envelope (handler Err / arg-decode) — NO code.
        assert_eq!(
            tool_status_from_result(
                r#"{"error":"tool argument decode failed: missing field `path`"}"#
            ),
            ToolStatus::Error,
            "a bare error envelope with no `code` must render as failed",
        );
        // Permission denial arrives as a bare error envelope too.
        assert_eq!(
            tool_status_from_result(r#"{"error":"denied: not allowed"}"#),
            ToolStatus::Error,
        );
        // A legacy/explicit denied code still counts.
        assert_eq!(
            tool_status_from_result(r#"{"code":"denied"}"#),
            ToolStatus::Error,
        );
    }

    #[test]
    fn tool_status_treats_successes_as_done() {
        // Success envelope — no `error` field is serialized.
        assert_eq!(
            tool_status_from_result(r#"{"code":"ok","summary":"3 hits"}"#),
            ToolStatus::Done,
        );
        // Truncated is a *successful* capped call, not a failure.
        assert_eq!(
            tool_status_from_result(r#"{"code":"truncated","data":{"n":1}}"#),
            ToolStatus::Done,
        );
        // An explicit null error must not be read as a failure.
        assert_eq!(
            tool_status_from_result(r#"{"code":"ok","error":null}"#),
            ToolStatus::Done,
        );
        // A nested data.error is not a top-level failure.
        assert_eq!(
            tool_status_from_result(r#"{"code":"ok","data":{"error":"inner"}}"#),
            ToolStatus::Done,
        );
        // Non-JSON body (external plain-text tool) → done.
        assert_eq!(tool_status_from_result("just some text"), ToolStatus::Done);
    }

    #[test]
    fn a_clamped_bash_result_settles_like_a_whole_one() {
        // `bash` reports a clamped output as `truncated` (one meaning of the
        // code, see `ToolCode`). The TUI glyph is the same as for the whole
        // output of a command that succeeded, and a failing clamped command
        // still shows as failed.
        let whole = r#"{"code":"ok","summary":"exit=0: row 1","data":{"exit":0,"output":"row 1\nrow 2","truncated":false,"total_bytes":10,"key_lines":[]}}"#;
        let clamped = r#"{"code":"truncated","summary":"exit=0: row 1","data":{"exit":0,"output":"row 1\n…[90000 chars omitted]…\nrow 6000","truncated":true,"total_bytes":90000,"key_lines":[]}}"#;
        let failed = r#"{"code":"error","summary":"exit=1: boom","error":"command exited with code 1","data":{"exit":1,"output":"…[90000 chars omitted]…\nboom","truncated":true,"total_bytes":90000,"key_lines":["error: boom"]}}"#;
        assert_eq!(tool_status_from_result(clamped), ToolStatus::Done);
        assert_eq!(
            tool_status_from_result(clamped),
            tool_status_from_result(whole),
        );
        assert_eq!(tool_status_from_result(failed), ToolStatus::Error);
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
                result: r#"{"code":"truncated","summary":"exit=0: 1","data":{"exit":0,"output":"1\n…[9000 chars omitted]…\n6000","truncated":true,"total_bytes":25000,"key_lines":[]}}"#
                    .to_string(),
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
            app.conversation.pending_blocks.first(),
            Some(TurnBlock::Text { text }) if text == "answer"
        ));

        handle_agent_event(&mut app, AgentEvent::TurnIdle).await;
        assert!(!app.turn.is_streaming);
    }

    /// A turn that starts compacting to make room says so (§9.9) before the
    /// summary's model call.
    #[tokio::test]
    async fn compacting_renders_as_a_notice() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, AgentEvent::Compacting).await;
        assert!(matches!(
            app.conversation.pending_blocks.as_slice(),
            [TurnBlock::System { text }] if text == agent::present::COMPACTING
        ));
    }

    /// An automatic compaction, after a turn or inside one, reads as the
    /// manual `/compact`'s notice (§9.9), never as a tool row. ACP relays the
    /// same words as a notice; one-shot prints the in-turn one on stderr and
    /// skips the rest (stdout carries only the answer).
    #[tokio::test]
    async fn compacted_renders_as_a_notice() {
        for in_turn in [false, true] {
            let mut app = test_app();
            if in_turn {
                app.start_stream();
            }

            handle_agent_event(
                &mut app,
                AgentEvent::Compacted {
                    before: 42,
                    after: 6,
                    in_turn,
                },
            )
            .await;

            assert!(
                matches!(
                    app.conversation.pending_blocks.as_slice(),
                    [TurnBlock::System { text }] if text == "Compacted 42 messages → 6"
                ),
                "in_turn {in_turn}"
            );
        }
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
                },
            )
            .await;
            assert_eq!(app.turn.context_used_tokens, used);
        }
        assert_eq!(app.turn.context_window_tokens, 32_768);
        assert!(app.turn.is_streaming, "a count does not end the turn");
    }

    /// A silent cut is a notice (§9.9) in the turn, like a compaction.
    #[tokio::test]
    async fn a_silent_cut_is_a_notice() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(
            &mut app,
            AgentEvent::PromptCut {
                expected: 9_100,
                reported: 4_000,
            },
        )
        .await;
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::System { text }] if text
                    == "The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
    }

    /// A thinking cut-off is a notice (§9.9) in the turn, like a silent cut.
    #[tokio::test]
    async fn a_thinking_cut_off_is_a_notice() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
            },
        )
        .await;
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::System { text }] if text
                    == "The model thought for 2.5k tokens, past its 2k limit; asked again without thinking"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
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
        assert!(app.conversation.active_block.is_none());
        assert!(app.conversation.pending_blocks.is_empty());
        assert!(app.session_id.is_none());

        handle_agent_event(&mut app, AgentEvent::SessionCleared).await;

        assert!(!app.turn.suppress_agent_events_until_session_cleared);
        assert!(!app.turn.is_streaming);
        assert!(app.session_id.is_none());
    }

    /// A mode change confirmed mid-turn reaches the status bar without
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
        };

        handle_agent_event(&mut app, changed("s-1", "bypass")).await;
        assert_eq!(app.permission_mode(), capability_permission::Mode::Bypass);
        assert!(app.turn.is_streaming, "the turn keeps streaming");
        assert!(matches!(
            &app.conversation.active_block,
            Some(TurnBlock::Text { text }) if text == "partial"
        ));
        assert!(
            app.conversation.pending_blocks.is_empty(),
            "no transcript row"
        );

        handle_agent_event(&mut app, changed("s-2", "auto")).await;
        assert_eq!(app.permission_mode(), capability_permission::Mode::Bypass);

        handle_agent_event(&mut app, AgentEvent::SessionCleared).await;
        assert_eq!(app.permission_mode(), capability_permission::Mode::Default);
    }

    /// An effort change confirmed mid-turn reaches the status bar the same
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
        };

        handle_agent_event(&mut app, changed("s-1", "xhigh")).await;
        assert_eq!(app.effort_level(), "xhigh");
        assert!(app.turn.is_streaming, "the turn keeps streaming");
        assert!(matches!(
            &app.conversation.active_block,
            Some(TurnBlock::Text { text }) if text == "partial"
        ));
        assert!(app.conversation.pending_blocks.is_empty());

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
        };

        handle_agent_event(&mut app, changed("s-1", "claude")).await;
        assert_eq!(app.profile(), agent::config::Profile::Claude);
        assert!(app.turn.is_streaming, "the turn keeps streaming");
        assert!(matches!(
            &app.conversation.active_block,
            Some(TurnBlock::Text { text }) if text == "partial"
        ));
        assert!(app.conversation.pending_blocks.is_empty());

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
        let Some(block @ TurnBlock::AgentGone) = app.conversation.pending_blocks.last() else {
            panic!("{:?}", app.conversation.pending_blocks);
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
        assert!(app.turn.started_tools.is_empty(), "the call is settled");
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

    /// A step whose `ToolEnd` never came is settled when the turn ends, not
    /// printed running: the one still active and the one text pushed out of
    /// it alike, in start order and above the footer (or the problem), whether
    /// the turn finished or ended incomplete.
    #[tokio::test]
    async fn a_step_that_lost_its_end_settles_when_the_turn_ends() {
        for incomplete in [false, true] {
            for text_between in [false, true] {
                let mut app = test_app();
                app.start_stream();
                handle_agent_event(&mut app, start_bash("c1")).await;
                handle_agent_event(&mut app, start_bash("c2")).await;
                if text_between {
                    handle_agent_event(&mut app, text_delta("Reading.")).await;
                }
                let end = if incomplete {
                    AgentEvent::TurnIncomplete {
                        ending: agent::TurnIncomplete {
                            reason: agent::IncompleteReason::Stalled,
                            promised: "Let me read:".to_string(),
                            recovery_spent: false,
                        },
                    }
                } else {
                    AgentEvent::Done {
                        input_tokens: 1,
                        output_tokens: 1,
                    }
                };
                handle_agent_event(&mut app, end).await;
                handle_agent_event(&mut app, AgentEvent::TurnIdle).await;

                let case = format!("incomplete: {incomplete}, text between: {text_between}");
                assert!(app.conversation.running_steps.is_empty(), "{case}");
                assert!(app.conversation.active_block.is_none(), "{case}");
                let blocks = &app.conversation.pending_blocks;
                let settled = agent::present::unfinished_step(agent::present::STEP_NO_RESULT);
                let steps: Vec<(usize, &str)> = blocks
                    .iter()
                    .enumerate()
                    .filter_map(|(at, block)| match block {
                        TurnBlock::ToolCall {
                            call_id,
                            status,
                            result,
                            ..
                        } => {
                            assert_eq!(*status, ToolStatus::Error, "{case}: {call_id}");
                            assert_eq!(result.as_deref(), Some(settled.as_str()), "{case}");
                            Some((at, call_id.as_str()))
                        }
                        _ => None,
                    })
                    .collect();
                let ids: Vec<&str> = steps.iter().map(|(_, id)| *id).collect();
                assert_eq!(ids, ["c1", "c2"], "{case}: start order: {blocks:?}");
                let end = blocks
                    .iter()
                    .position(|block| {
                        matches!(
                            block,
                            TurnBlock::Stats { .. } | TurnBlock::Incomplete { .. }
                        )
                    })
                    .expect("the footer or the problem");
                assert!(
                    steps.iter().all(|(at, _)| *at < end),
                    "{case}: the steps go above it: {blocks:?}"
                );
                assert!(app.turn.started_tools.is_empty(), "{case}");
            }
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

    /// The run's rejection of the one stream it stopped for thinking too long:
    /// `draft`, the end of the text held, is the draft.
    fn stream_rejected(draft: &str) -> AgentEvent {
        AgentEvent::DraftRejected {
            capability: "lulu".to_string(),
            reason: "the reply was stopped while the model was still thinking".to_string(),
            draft_solid_bytes: Some(agent::present::solid_bytes(draft)),
        }
    }

    fn shown_blocks(app: &App) -> Vec<&TurnBlock> {
        app.conversation
            .transcript_cells
            .iter()
            .map(|cell| &cell.block)
            .chain(app.conversation.pending_blocks.iter())
            .collect()
    }

    /// A reply cut at the length limit and continued keeps its first part when
    /// the continuation is stopped for thinking too long (#319): the row
    /// holds only the stopped stream's text, the first part stays shown as
    /// text before it, and `/copy` carries on from it into the rest.
    #[tokio::test]
    async fn a_cut_after_a_continuation_leaves_the_earlier_reply_standing() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;

        handle_agent_event(&mut app, stream_rejected("ld draft")).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::Text { text: earlier }, TurnBlock::RejectedDraft { text: draft, .. }]
                    if earlier == "Hello wor" && draft == "ld draft"
            ),
            "{shown:?}"
        );
        assert_eq!(app.conversation.last_response, "Hello wor");

        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("ld!")).await;
        assert_eq!(
            app.conversation.last_response, "Hello world!",
            "`/copy` holds the reply the run kept, whole"
        );
    }

    /// A rejection of the whole text still takes back all of it, a reply
    /// continued after the length limit included: the rewrite starts clean.
    #[tokio::test]
    async fn a_veto_after_a_continuation_takes_back_the_whole_reply() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(&mut app, text_delta("ld")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::RejectedDraft { text, .. }] if text == "Hello world"
            ),
            "{shown:?}"
        );
        assert!(app.conversation.last_response.is_empty());
    }

    /// Paragraphs of the earlier reply already printed are left alone when the
    /// draft is all in the tail: nothing is reprinted.
    #[tokio::test]
    async fn a_cut_after_a_continuation_leaves_printed_paragraphs_alone() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("First paragraph.\n\nSecond wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        assert!(
            app.conversation.transcript_cells.iter().any(
                |cell| matches!(&cell.block, TurnBlock::Text { text } if text.starts_with("First"))
            ),
            "the first paragraph is on screen"
        );

        handle_agent_event(&mut app, stream_rejected("ld draft")).await;

        assert!(
            matches!(
                shown_blocks(&app).as_slice(),
                [TurnBlock::Text { text: printed }, TurnBlock::Text { text: earlier }, TurnBlock::RejectedDraft { text: draft, .. }]
                    if printed.starts_with("First paragraph.")
                        && earlier == "Second wor"
                        && draft == "ld draft"
            ),
            "{:?}",
            shown_blocks(&app)
        );
        assert!(
            app.conversation.reflow.pending_until().is_none(),
            "nothing printed was taken back"
        );
        assert_eq!(
            app.conversation.last_response,
            "First paragraph.\n\nSecond wor"
        );
    }

    /// A draft that reaches back into printed paragraphs takes those back and
    /// leaves the earlier reply before them, printed again by the reflow.
    #[tokio::test]
    async fn a_cut_draft_that_was_printed_leaves_the_earlier_reply_before_its_row() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Earlier reply.\n\n")).await;
        handle_agent_event(&mut app, text_delta("Draft one.\n\nDraft two")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        assert!(app.conversation.pending_blocks.is_empty());

        handle_agent_event(&mut app, stream_rejected("Draft one.\n\nDraft two")).await;

        let cells: Vec<&TurnBlock> = app
            .conversation
            .transcript_cells
            .iter()
            .map(|cell| &cell.block)
            .collect();
        assert!(
            matches!(
                cells.as_slice(),
                [TurnBlock::Text { text: earlier }, TurnBlock::RejectedDraft { text: draft, .. }]
                    if earlier.trim_end() == "Earlier reply."
                        && draft == "Draft one.\n\nDraft two"
            ),
            "{cells:?}"
        );
        assert!(app.conversation.reflow.pending_until().is_some());
    }

    /// The TUI trims the blank lines between its blocks, so a count that
    /// included them would land short: the draft is found by the text that is
    /// not whitespace.
    #[tokio::test]
    async fn the_draft_is_found_though_blank_lines_were_trimmed() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("First.\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        // Four blank lines open the stream the run stops: the TUI drops them
        // once it peels the block.
        handle_agent_event(&mut app, text_delta("\n\n\n\nSecond draft")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);

        handle_agent_event(&mut app, stream_rejected("\n\n\n\nSecond draft")).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::Text { text: earlier }, TurnBlock::RejectedDraft { text: draft, .. }]
                    if earlier.trim() == "First." && draft == "Second draft"
            ),
            "{shown:?}"
        );
    }

    /// A call after the rejection ends the reply the `/copy` carried on: the
    /// text after the call starts over.
    #[tokio::test]
    async fn a_call_after_the_rejection_ends_the_reply_copy_carries_on() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        handle_agent_event(&mut app, stream_rejected("ld draft")).await;
        let args = serde_json::json!({"path": "a.rs"});
        handle_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                label: crate::registration::label_of("read", &args),
                name: "read".to_string(),
                args,
                call_id: "c1".to_string(),
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("Done.")).await;
        assert_eq!(app.conversation.last_response, "Done.");
    }

    /// The first part a cut left standing is provisional: a gate that then
    /// rejects the whole reply (no count) takes it back with the rest, past
    /// the row that kept it, and the stopped stream's row and the notice stay
    /// behind the new row. The recorded answer is the rewrite alone.
    #[tokio::test]
    async fn a_veto_after_a_cut_continuation_takes_back_the_whole_reply() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        handle_agent_event(&mut app, stream_rejected("ld draft")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("ld!")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [
                    TurnBlock::RejectedDraft { text: whole, continues: false, .. },
                    TurnBlock::RejectedDraft { text: stream, continues: true, .. },
                    TurnBlock::System { .. },
                ] if whole == "Hello world!" && stream == "ld draft"
            ),
            "{shown:?}"
        );
        assert!(app.conversation.last_response.is_empty());
        assert!(!app.conversation.copy_continues);
    }

    /// The same when the first part, its row and the notice are printed, and
    /// when a live notice and the retry's text are still waiting after them:
    /// the veto reaches back over the printed text, and the reflow reprints.
    #[tokio::test]
    async fn a_veto_after_a_cut_continuation_reaches_printed_text() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("First paragraph.\n\nSecond wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        handle_agent_event(&mut app, stream_rejected("ld draft")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        // The notice and the retry's text are live when the veto comes.
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("ld!")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let cells: Vec<&TurnBlock> = app
            .conversation
            .transcript_cells
            .iter()
            .map(|cell| &cell.block)
            .collect();
        assert!(
            matches!(
                cells.as_slice(),
                [
                    TurnBlock::RejectedDraft { text: whole, .. },
                    TurnBlock::RejectedDraft { text: stream, continues: true, .. },
                ] if whole == "First paragraph.\n\nSecond world!" && stream == "ld draft"
            ),
            "{cells:?}"
        );
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::System { .. }]
            ),
            "the notice stays behind the rows: {:?}",
            app.conversation.pending_blocks
        );
        assert!(app.conversation.reflow.pending_until().is_some());
    }

    /// A text, a live thought, more text, then a rejection (#318): the printed
    /// first text is part of the draft though the thought and the second text
    /// are still live; the thought stays, behind the row.
    #[tokio::test]
    async fn a_rejection_reaches_printed_text_past_a_live_thought() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("First part.")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        // The first text settled with the thought's start and is printed; the
        // thought is live until the second text opens.
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        handle_agent_event(&mut app, text_delta("Second part.")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::RejectedDraft { text, .. }, TurnBlock::Thinking { .. }]
                    if text == "First part.Second part."
            ),
            "{shown:?}"
        );
    }

    /// `/copy` does not carry a cut's first part into the next turn.
    #[tokio::test]
    async fn the_copy_a_cut_carried_on_ends_with_its_turn() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        handle_agent_event(&mut app, stream_rejected("ld draft")).await;
        assert_eq!(app.conversation.last_response, "Hello wor");

        // The turn ends (stopped, say) before the retry's text streams.
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Next.")).await;
        assert_eq!(app.conversation.last_response, "Next.");
    }

    /// The first part was printed before the cut, so the stopped stream's row
    /// has no text of its own to hold it: a veto of the whole reply still
    /// reaches back over the row to the printed first part.
    #[tokio::test]
    async fn a_veto_reaches_a_first_part_that_was_printed_before_the_cut() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("First.\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        handle_agent_event(&mut app, text_delta("Second draft")).await;
        handle_agent_event(&mut app, stream_rejected("Second draft")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("Rest.")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [
                    TurnBlock::RejectedDraft { text: whole, .. },
                    TurnBlock::RejectedDraft { text: stream, .. },
                    TurnBlock::System { .. },
                ] if whole.trim_end() == "First.\n\nRest." && stream == "Second draft"
            ),
            "{shown:?}"
        );
    }

    /// Two streams of one reply stopped in turn (a broken stream sent again,
    /// then a cut): a veto of the whole reply reaches back over both rows.
    #[tokio::test]
    async fn a_veto_reaches_back_over_two_stopped_streams() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        handle_agent_event(&mut app, stream_rejected("ld draft")).await;
        handle_agent_event(&mut app, text_delta("ld again")).await;
        handle_agent_event(&mut app, stream_rejected("ld again")).await;
        handle_agent_event(&mut app, text_delta("ld!")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [
                    TurnBlock::RejectedDraft { text: whole, .. },
                    TurnBlock::RejectedDraft { .. },
                    TurnBlock::RejectedDraft { .. },
                ] if whole == "Hello world!"
            ),
            "{shown:?}"
        );
    }

    /// A cut stream usually opens with thinking, so a thought sits between the
    /// first part and the stopped stream's text: `/copy` still carries the
    /// first part into the rest, as the reply the run records.
    #[tokio::test]
    async fn the_copy_of_a_cut_reply_survives_a_thought_between_its_parts() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Hello wor")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("ld draft")).await;
        handle_agent_event(&mut app, stream_rejected("ld draft")).await;
        assert_eq!(app.conversation.last_response, "Hello wor");

        handle_agent_event(&mut app, text_delta("ld!")).await;

        assert_eq!(app.conversation.last_response, "Hello world!");
    }

    /// A cut stream usually opens with thinking, so a thought sits between the
    /// reply's first part and the stopped stream's text: it stays before the
    /// row, with the first part, whether that is still live or printed, and a
    /// thought inside the draft goes behind the row.
    #[tokio::test]
    async fn a_thought_before_the_stopped_streams_text_stays_before_its_row() {
        for printed in [false, true] {
            let mut app = test_app();
            app.start_stream();
            let first = if printed { "Earlier.\n\n" } else { "Hello wor" };
            handle_agent_event(&mut app, text_delta(first)).await;
            handle_agent_event(
                &mut app,
                AgentEvent::ThinkingDelta {
                    data: "hmm".to_string(),
                },
            )
            .await;
            if printed {
                let _ = crate::scrollback::pending_lines(&mut app, 80);
            }
            handle_agent_event(&mut app, text_delta("ld draft")).await;

            handle_agent_event(&mut app, stream_rejected("ld draft")).await;

            let shown = shown_blocks(&app);
            assert!(
                matches!(
                    shown.as_slice(),
                    [TurnBlock::Text { .. }, TurnBlock::Thinking { .. }, TurnBlock::RejectedDraft { text, .. }]
                        if text == "ld draft"
                ),
                "printed {printed}: {shown:?}"
            );
        }
    }

    /// A draft that reaches into printed text, with a live thought inside it:
    /// the thought goes behind the row, the earlier text stays before it.
    #[tokio::test]
    async fn a_thought_inside_a_printed_draft_goes_behind_its_row() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Earlier.\n\nDraft one.\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("Draft two.")).await;

        handle_agent_event(&mut app, stream_rejected("Draft one.\n\nDraft two.")).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::Text { text: earlier }, TurnBlock::RejectedDraft { text: draft, .. }, TurnBlock::Thinking { .. }]
                    if earlier.trim_end() == "Earlier." && draft == "Draft one.\n\nDraft two."
            ),
            "{shown:?}"
        );
    }

    /// Text cut for repeating itself, new text after its notice, then a
    /// rejection (#318): the cut text is part of the draft, whether all of it
    /// is live or the first text is printed and only the notice and the new
    /// text are live, and the notice stays behind the row. What streamed of
    /// the loop is not in the row.
    #[tokio::test]
    async fn a_draft_split_by_a_repeat_cut_notice_is_rejected_whole() {
        for printed in [false, true] {
            let mut app = test_app();
            app.start_stream();
            let (first, loop_bytes) = if printed {
                ("First.\n\nLOOP\n\n", 6)
            } else {
                ("First.\n\nLOOP", 4)
            };
            handle_agent_event(&mut app, text_delta(first)).await;
            if printed {
                let _ = crate::scrollback::pending_lines(&mut app, 80);
            }
            handle_agent_event(
                &mut app,
                AgentEvent::RepeatCut {
                    dropped: 600,
                    bytes: loop_bytes,
                },
            )
            .await;
            handle_agent_event(&mut app, text_delta("Then.")).await;

            handle_agent_event(&mut app, draft_rejected()).await;

            let shown = shown_blocks(&app);
            assert!(
                matches!(
                    shown.as_slice(),
                    [TurnBlock::RejectedDraft { text, .. }, TurnBlock::System { .. }]
                        if text == "First.\n\nThen."
                ),
                "printed {printed}: {shown:?}"
            );
        }
    }

    /// A silent prompt cut between a draft and its rejection is a notice the
    /// draft's row leaves behind it (printed text, live notice).
    #[tokio::test]
    async fn a_notice_before_a_rejection_does_not_keep_the_printed_draft() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Draft.\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        handle_agent_event(
            &mut app,
            AgentEvent::PromptCut {
                expected: 9_100,
                reported: 4_000,
            },
        )
        .await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::RejectedDraft { text, .. }, TurnBlock::System { .. }]
                    if text.trim_end() == "Draft."
            ),
            "{shown:?}"
        );
    }

    /// A loop already printed to scrollback is taken off it (#322): the
    /// paragraphs before it stay, a reflow reprints without the loop, and the
    /// notice stands for it. A reply that was all loop leaves only the notice.
    #[tokio::test]
    async fn a_printed_loop_is_taken_off_the_screen() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("answer\n\nLOOP\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        assert_eq!(app.conversation.transcript_cells.len(), 1);

        handle_agent_event(
            &mut app,
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 6,
            },
        )
        .await;

        let shown = shown_blocks(&app);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::Text { text }, TurnBlock::System { .. }] if text == "answer\n\n"
            ),
            "{shown:?}"
        );
        assert!(app.conversation.reflow.pending_until().is_some());
        assert_eq!(app.conversation.last_response, "answer\n\n");

        let mut all_loop = test_app();
        all_loop.start_stream();
        handle_agent_event(&mut all_loop, text_delta("LOOP\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut all_loop, 80);
        handle_agent_event(
            &mut all_loop,
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 6,
            },
        )
        .await;
        let shown = shown_blocks(&all_loop);
        assert!(
            matches!(shown.as_slice(), [TurnBlock::System { .. }]),
            "{shown:?}"
        );
        assert!(all_loop.conversation.last_response.is_empty());
        assert!(all_loop.conversation.reflow.pending_until().is_some());

        // A loop that spans the printed cell and the live block.
        let mut spanning = test_app();
        spanning.start_stream();
        handle_agent_event(&mut spanning, text_delta("answer\n\nLOOP\n\n")).await;
        let _ = crate::scrollback::pending_lines(&mut spanning, 80);
        handle_agent_event(&mut spanning, text_delta("LOOP")).await;
        handle_agent_event(
            &mut spanning,
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 10,
            },
        )
        .await;
        let shown = shown_blocks(&spanning);
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::Text { text }, TurnBlock::System { .. }] if text == "answer\n\n"
            ),
            "{shown:?}"
        );
        assert!(spanning.conversation.reflow.pending_until().is_some());
    }

    /// A repeating reply that was stopped is a notice (§9.9) in the turn.
    #[tokio::test]
    async fn a_repeat_cut_is_a_notice() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("answerLOOP")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 4,
            },
        )
        .await;
        assert_eq!(
            app.conversation.last_response, "answer",
            "`/copy` has no loop"
        );
        // The loop is off the screen; the notice stands for it.
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::Text { text: shown }, TurnBlock::System { text }]
                    if shown == "answer"
                        && text == "The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
    }

    /// Text, a thought, more text, all printed (the thought settled when the
    /// second text began), then a rejection: the printed thought cell does not
    /// end the draft, and it stays behind the row.
    #[tokio::test]
    async fn a_printed_draft_with_a_thought_inside_is_rejected_whole() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("First part.")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("Second part.")).await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);

        handle_agent_event(&mut app, draft_rejected()).await;

        let shown: Vec<&TurnBlock> = app
            .conversation
            .transcript_cells
            .iter()
            .map(|cell| &cell.block)
            .chain(app.conversation.pending_blocks.iter())
            .collect();
        assert!(
            matches!(
                shown.as_slice(),
                [TurnBlock::RejectedDraft { text, .. }, TurnBlock::Thinking { .. }]
                    if text == "First part.Second part."
            ),
            "{shown:?}"
        );
    }

    /// The same, with a frame drawn between the notice and the veto (a gate
    /// runs between them, so one almost always is): the draft and the notice
    /// are printed by then, and the draft is still taken back.
    #[tokio::test]
    async fn a_printed_repeat_cut_reply_that_is_then_rejected_is_still_a_draft() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("answerLOOP")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 4,
            },
        )
        .await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        assert!(
            app.conversation
                .transcript_cells
                .iter()
                .any(|cell| matches!(cell.block, TurnBlock::Text { .. })),
            "the draft is on screen"
        );

        handle_agent_event(&mut app, draft_rejected()).await;

        let cells: Vec<&TurnBlock> = app
            .conversation
            .transcript_cells
            .iter()
            .map(|cell| &cell.block)
            .collect();
        assert!(
            matches!(
                cells.as_slice(),
                [TurnBlock::RejectedDraft { text, .. }, TurnBlock::System { .. }]
                    if text == "answer"
            ),
            "{cells:?}"
        );
        assert!(app.conversation.pending_blocks.is_empty());
        assert!(app.conversation.reflow.pending_until().is_some());
    }

    /// A cut reply a gate then vetoes is still a draft: the notice that came
    /// between does not keep it standing as the answer.
    #[tokio::test]
    async fn a_repeat_cut_reply_that_is_then_rejected_is_still_a_draft() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("answerLOOP")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::RepeatCut {
                dropped: 600,
                bytes: 4,
            },
        )
        .await;
        handle_agent_event(&mut app, draft_rejected()).await;

        let blocks = &app.conversation.pending_blocks;
        assert!(
            matches!(
                blocks.as_slice(),
                [TurnBlock::RejectedDraft { .. }, TurnBlock::System { .. }]
            ),
            "{blocks:?}"
        );
        assert!(
            !blocks
                .iter()
                .any(|block| matches!(block, TurnBlock::Text { .. })),
            "no draft is left standing as the answer: {blocks:?}"
        );
    }

    /// Text, then a thought, then the rejection: the thought streamed after
    /// the draft must not hide it, so the draft is still never an answer.
    #[tokio::test]
    async fn a_draft_followed_by_a_thought_is_still_rejected_whole() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Let me think.")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        handle_agent_event(&mut app, draft_rejected()).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingCut {
                thought: 2_500,
                limit: 2_000,
            },
        )
        .await;

        let blocks = &app.conversation.pending_blocks;
        assert!(
            matches!(
                blocks.as_slice(),
                [
                    TurnBlock::RejectedDraft { text, .. },
                    TurnBlock::Thinking { text: thought, .. },
                    TurnBlock::System { .. },
                ] if text == "Let me think." && thought == "hmm"
            ),
            "{blocks:?}"
        );
        assert!(
            !blocks
                .iter()
                .any(|block| matches!(block, TurnBlock::Text { .. })),
            "the draft is not left standing as the answer: {blocks:?}"
        );
    }

    /// The real shape of the same turn: a frame draws between the text and
    /// the thought, so the draft is already printed when it is rejected. It is
    /// reclaimed from the printed cells, and the thought stays behind its row.
    #[tokio::test]
    async fn a_printed_draft_followed_by_a_thought_is_still_rejected_whole() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Let me think.")).await;
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        let _ = crate::scrollback::pending_lines(&mut app, 80);
        assert!(
            app.conversation
                .transcript_cells
                .iter()
                .any(|cell| matches!(cell.block, TurnBlock::Text { .. })),
            "the draft is on screen"
        );

        handle_agent_event(&mut app, draft_rejected()).await;

        let cells: Vec<&TurnBlock> = app
            .conversation
            .transcript_cells
            .iter()
            .map(|cell| &cell.block)
            .collect();
        assert!(
            matches!(
                cells.last(),
                Some(TurnBlock::RejectedDraft { text, .. }) if text == "Let me think."
            ),
            "{cells:?}"
        );
        assert!(
            !cells
                .iter()
                .any(|block| matches!(block, TurnBlock::Text { .. })),
            "no draft is left standing as the answer: {cells:?}"
        );
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::Thinking { text, .. }] if text == "hmm"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
        assert!(
            app.conversation.reflow.pending_until().is_some(),
            "printed rows are replaced by a reflow"
        );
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
        assert_eq!(app.conversation.transcript_cells.len(), 3);
        handle_agent_event(&mut app, text_delta("src.")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        let blocks: Vec<&TurnBlock> = app
            .conversation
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
        assert!(app.conversation.pending_blocks.is_empty());
        assert!(app.conversation.active_block.is_none());
        assert!(
            app.conversation.last_response.is_empty(),
            "/copy must not hold the draft"
        );
        assert!(
            app.conversation.reflow.pending_until().is_some(),
            "printed draft rows are replaced by a reflow"
        );

        handle_agent_event(&mut app, text_delta("There are 3.")).await;
        assert!(matches!(
            &app.conversation.active_block,
            Some(TurnBlock::Text { text }) if text == "There are 3."
        ));
        assert_eq!(app.conversation.last_response, "There are 3.");

        // `ctrl+o` shows the draft: the rejected draft is the last step.
        assert!(app.open_detail());
        let (content, count) = app.detail_content().unwrap();
        assert_eq!(count, 1);
        assert!(
            crate::turn::detail::plain(&content.body).contains("All in src."),
            "{:?}",
            content.body
        );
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
                args: serde_json::json!({ "command": "cargo test" }),
                session_rule: None,
            },
        )
        .await;
        assert!(app.detail.is_none());
        assert!(app.turn.approval_prompt.is_some());
    }

    /// An incomplete turn keeps the narration it streamed, closes it with the
    /// shared `▲` notice before the stats row, and leaves `/copy` nothing to
    /// take as the answer.
    #[tokio::test]
    async fn an_incomplete_turn_ends_on_the_notice_not_on_its_narration() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, text_delta("Let me read the remaining crates:")).await;

        handle_agent_event(
            &mut app,
            AgentEvent::TurnIncomplete {
                ending: agent::TurnIncomplete {
                    reason: agent::IncompleteReason::Stalled,
                    promised: "Let me read the remaining crates:".to_string(),
                    recovery_spent: false,
                },
            },
        )
        .await;
        handle_agent_event(
            &mut app,
            AgentEvent::Done {
                input_tokens: 2,
                output_tokens: 1,
            },
        )
        .await;

        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [
                    TurnBlock::Text { text: narration },
                    TurnBlock::Incomplete { ending },
                    TurnBlock::Stats { .. },
                ] if narration == "Let me read the remaining crates:"
                    && ending.promised == "Let me read the remaining crates:"
                    && !ending.recovery_spent
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
        // The shared notice's words: its title, then what went wrong.
        let rows = rendered(&app.conversation.pending_blocks[1]);
        let notice = agent::IncompleteReason::Stalled.notice("Let me read the remaining crates:");
        assert_eq!(rows[0], "  ▲ Stopped before finishing");
        assert!(
            notice.starts_with("Stopped before finishing: it said"),
            "{notice}"
        );
        assert_eq!(
            rows[1].trim(),
            "It said \"Let me read the remaining crates:\" but made no tool call."
        );
        assert!(
            app.conversation.last_response.is_empty(),
            "/copy must not take the narration as the answer"
        );
        assert_eq!(
            app.turn.redo,
            Some(Redo::Resume),
            "enter resumes it until the next turn starts"
        );
        app.start_stream();
        assert_eq!(app.turn.redo, None);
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

    /// A server out of memory is a failed run worth running again: its own
    /// failure, with `enter try again` offered.
    #[tokio::test]
    async fn a_server_out_of_memory_offers_try_again() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(
            &mut app,
            AgentEvent::Error {
                message: "Model does not fit under the dynamic memory ceiling".to_string(),
                source: AgentErrorSource::OutOfMemory,
            },
        )
        .await;
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::Failed { failure: Failure::OutOfMemory, message }]
                    if message == "Model does not fit under the dynamic memory ceiling"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
        assert_eq!(app.turn.redo, Some(Redo::TryAgain));
        assert!(!app.turn.is_streaming);
    }

    /// A failed run is a `✗` problem state whose `enter` tries it again; a
    /// session-layer failure and a turn you stopped offer nothing to redo.
    #[tokio::test]
    async fn a_failed_turn_offers_try_again_and_a_stopped_one_does_not() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(
            &mut app,
            AgentEvent::Error {
                message: "model: request: connection refused".to_string(),
                source: AgentErrorSource::Run,
            },
        )
        .await;
        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [TurnBlock::Failed { failure: Failure::Run, message }]
                    if message == "model: request: connection refused"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
        assert_eq!(app.turn.redo, Some(Redo::TryAgain));
        assert!(!app.turn.is_streaming);

        // `/retry` with nothing to retry fails in the session layer: `enter`
        // would run it again and fail the same way, so it is not offered.
        app.conversation.pending_blocks.clear();
        app.start_stream();
        handle_agent_event(
            &mut app,
            AgentEvent::Error {
                message: "Nothing to retry: this conversation has no question yet.".to_string(),
                source: AgentErrorSource::Agent,
            },
        )
        .await;
        assert_eq!(app.turn.redo, None);
        let [block @ TurnBlock::Failed { .. }] = app.conversation.pending_blocks.as_slice() else {
            panic!("{:?}", app.conversation.pending_blocks);
        };
        let rows = rendered(block);
        assert!(
            rows.iter().all(|row| !row.contains("enter")),
            "no enter key: {rows:?}"
        );

        app.conversation.pending_blocks.clear();
        app.start_stream();
        app.turn.stream_start =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(12));
        handle_agent_event(
            &mut app,
            AgentEvent::Error {
                message: "Cancelled".to_string(),
                source: AgentErrorSource::Cancel,
            },
        )
        .await;
        let [block @ TurnBlock::Cancelled { elapsed_ms }] =
            app.conversation.pending_blocks.as_slice()
        else {
            panic!("{:?}", app.conversation.pending_blocks);
        };
        assert!((12_000..13_000).contains(elapsed_ms), "{elapsed_ms}");
        assert_eq!(rendered(block), ["  ⊘ Stopped by you after 12s"]);
        assert_eq!(app.turn.redo, None);
    }

    /// The second strike ends on the give-up notice: retry, rephrase, or
    /// switch model.
    #[tokio::test]
    async fn a_second_strike_ends_on_the_give_up_notice() {
        let mut app = test_app();
        app.start_stream();
        let ending = agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: "Let me read the rest:".to_string(),
            recovery_spent: true,
        };
        handle_agent_event(
            &mut app,
            AgentEvent::TurnIncomplete {
                ending: ending.clone(),
            },
        )
        .await;

        let Some(block @ TurnBlock::Incomplete { ending: shown }) =
            app.conversation.pending_blocks.last()
        else {
            panic!("{:?}", app.conversation.pending_blocks);
        };
        assert_eq!(*shown, ending);
        assert!(ending
            .notice()
            .starts_with("Stopped again before finishing"));
        let rows = rendered(block);
        assert_eq!(rows[0], "  ▲ Stopped again before finishing");
        // The title is the SDK's, the one every frontend shows.
        assert_eq!(rows[0], format!("  ▲ {}", ending.title()));
        assert_eq!(
            rows.last().unwrap(),
            "    /retry start over  ·  /model try another model"
        );
        assert_eq!(app.turn.redo, None, "nothing resumes it on its own");
    }

    #[tokio::test]
    async fn a_rejected_draft_stops_at_the_thought_before_it() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(
            &mut app,
            AgentEvent::ThinkingDelta {
                data: "hmm".to_string(),
            },
        )
        .await;
        handle_agent_event(&mut app, text_delta("draft")).await;

        handle_agent_event(&mut app, draft_rejected()).await;

        assert!(
            matches!(
                app.conversation.pending_blocks.as_slice(),
                [
                    TurnBlock::Thinking { .. },
                    TurnBlock::RejectedDraft { text, .. },
                ] if text == "draft"
            ),
            "{:?}",
            app.conversation.pending_blocks
        );
        assert!(
            app.conversation.reflow.pending_until().is_none(),
            "nothing printed changed, so nothing is reprinted"
        );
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
        whole.conversation.pending_blocks.push(TurnBlock::Text {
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
            args: serde_json::json!({ "command": "echo hi" }),
            session_rule: None,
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
            .pending_blocks
            .iter()
            .chain(app.conversation.active_block.iter())
            .chain(app.conversation.running_steps.iter())
            .filter_map(|block| match block {
                TurnBlock::ToolCall {
                    call_id,
                    status,
                    result,
                    ..
                } => Some((call_id.clone(), status.clone(), result.clone())),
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
                    result: r#"{"error":"denied"}"#.to_string(),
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

    /// Two calls in parallel and a deny of either: the rows read in the order
    /// the calls started, the denied one saying why and the other stopped
    /// with the turn, never in the order they settled.
    #[tokio::test]
    async fn a_deny_with_calls_in_parallel_draws_them_in_start_order() {
        for denied in ["c1", "c2"] {
            let mut app = test_app();
            app.start_stream();
            handle_agent_event(&mut app, start_bash("c1")).await;
            handle_agent_event(&mut app, start_bash("c2")).await;
            handle_agent_event(&mut app, ask_bash(denied)).await;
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
            handle_agent_event(&mut app, stopped()).await;
            handle_agent_event(&mut app, AgentEvent::TurnIdle).await;

            let steps = steps(&app);
            let ids: Vec<&str> = steps.iter().map(|(id, ..)| id.as_str()).collect();
            assert_eq!(ids, ["c1", "c2"], "{denied} denied: {steps:?}");
            for (call_id, status, result) in &steps {
                let why = if call_id == denied {
                    agent::present::STEP_DENIED
                } else {
                    agent::present::STEP_STOPPED
                };
                assert_eq!(*status, ToolStatus::Error, "{denied} denied: {call_id}");
                assert_eq!(
                    result.as_deref(),
                    Some(agent::present::unfinished_step(why).as_str()),
                    "{denied} denied: {call_id}"
                );
            }
        }
    }

    /// A stop settles every step still running, the active one and those
    /// parked running beside it, as stopped: none reads `running` under the
    /// stop.
    #[tokio::test]
    async fn a_stop_settles_every_running_step() {
        let mut app = test_app();
        app.start_stream();
        handle_agent_event(&mut app, start_bash("c1")).await;
        handle_agent_event(&mut app, start_bash("c2")).await;
        handle_agent_event(&mut app, stopped()).await;
        handle_agent_event(&mut app, AgentEvent::TurnIdle).await;

        let steps = steps(&app);
        assert_eq!(steps.len(), 2, "{steps:?}");
        let stopped_result = agent::present::unfinished_step(agent::present::STEP_STOPPED);
        for (call_id, status, result) in steps {
            assert_eq!(status, ToolStatus::Error, "{call_id}");
            assert_eq!(
                result.as_deref(),
                Some(stopped_result.as_str()),
                "{call_id}"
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

    /// Reasoning shows its last rows live under `◇ Thinking…`; blank lines
    /// are not rows. Settled, only the `◇ Thought for` row is printed, never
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
                "  ◇ Thinking…",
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
