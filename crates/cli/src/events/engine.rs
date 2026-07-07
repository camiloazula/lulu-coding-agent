//! Engine event handler — extends the active block, finalises tool calls,
//! captures stats/errors/stalls.

use engine::{EngineErrorSource, EngineEvent};
use serde_json::Value;

use crate::app::App;
use crate::turn::{ToolStatus, TurnBlock};

/// Classify a settled tool result as success or failure for the status glyph.
///
/// A tool failure reaches the UI in one of two envelope shapes, and both must
/// render as [`ToolStatus::Error`]:
///   - the canonical [`capabilities_core::ToolResponse`] with `"code":"error"`
///     (its `error`/`data` may also be present); and
///   - the bare `{"error":"…"}` envelope the runtime emits for a handler that
///     returned `Err` — argument-decode failures (`missing field …`), tool
///     internals (e.g. `use_skill`'s "Unknown skill"), and permission denials
///     (`{"error":"denied: …"}`). These carry NO `code`.
///
/// So the presence of a non-null top-level `error` field is itself proof of
/// failure: a *successful* `ToolResponse` never serializes `error` (it is
/// `skip_serializing_if = "Option::is_none"`), and `data.error` stays nested
/// under `data`. Without this, every `Err`-path failure fell through to
/// `Done` and showed a green check. A non-JSON body (an external plain-text
/// tool) has no envelope and is treated as done.
fn tool_status_from_result(result: &str) -> ToolStatus {
    let Ok(v) = serde_json::from_str::<Value>(result) else {
        return ToolStatus::Done;
    };
    let code = v.get("code").and_then(Value::as_str);
    let has_error = v.get("error").is_some_and(|e| !e.is_null());
    if matches!(code, Some("error" | "denied")) || has_error {
        ToolStatus::Error
    } else {
        ToolStatus::Done
    }
}

pub(crate) async fn handle_engine_event(app: &mut App, ev: EngineEvent) {
    if app.suppress_engine_events_until_session_cleared {
        if matches!(ev, EngineEvent::SessionCleared) {
            app.suppress_engine_events_until_session_cleared = false;
            app.finish_stream();
            app.session_id = None;
        }
        return;
    }

    match ev {
        // Stream deltas: extend the active block, or finalize the previous
        // one and open a fresh block of the correct kind. The boundary flush
        // is what makes earlier content visibly flow into scrollback as soon
        // as the model switches mode (e.g. thinking → text).
        EngineEvent::TextDelta { data } => app.append_text(&data),
        EngineEvent::ThinkingDelta { data } => app.append_thinking(&data),

        // Tool calls are their own block — each gets its own scrollback row.
        // We don't try to group consecutive tools; they each flush as ToolEnd
        // fires, so the user sees tools land in real time.
        EngineEvent::ToolStart {
            name,
            args,
            call_id,
        } => {
            app.flush_active();
            app.tool_started_at = Some(std::time::Instant::now());
            app.active_block = Some(TurnBlock::ToolCall {
                call_id,
                name,
                args,
                status: ToolStatus::Running,
                result: None,
                elapsed_ms: None,
            });
        }
        EngineEvent::ToolEnd { call_id, result } => {
            // Consume the per-call start instant BEFORE borrowing
            // `active_block` mutably below — otherwise the take() would
            // overlap the field borrow held by the `if let` bindings.
            let elapsed_ms = app
                .tool_started_at
                .take()
                .map(|start| start.elapsed().as_millis() as u64);
            // Most of the time the active block IS this tool call (serial
            // tool execution). Update + flush.
            let mut handled = false;
            if let Some(TurnBlock::ToolCall {
                call_id: cid,
                status,
                result: r,
                elapsed_ms: block_elapsed,
                ..
            }) = &mut app.active_block
            {
                if *cid == call_id {
                    *status = tool_status_from_result(&result);
                    *r = Some(result.clone());
                    *block_elapsed = elapsed_ms;
                    app.flush_active();
                    handled = true;
                }
            }
            // Edge case: tool already moved out of active (e.g. an interim
            // text delta opened a new block before ToolEnd arrived). Synthesize
            // a finalized ToolCall block so the result still lands.
            if !handled {
                app.flush_active();
                app.pending_blocks.push(TurnBlock::ToolCall {
                    call_id,
                    name: String::new(),
                    args: Value::Null,
                    status: tool_status_from_result(&result),
                    result: Some(result),
                    elapsed_ms,
                });
            }
        }

        // Mid-stream cumulative token counts. We just stash them on
        // App; the Working bar reads them each frame to render the
        // same `Xs - ↑in ↓out tokens` shape as the end-of-turn stats
        // line. Providers that don't ship incremental usage simply
        // skip this and the counts stay 0 until `Done`.
        EngineEvent::UsageUpdate {
            input_tokens,
            output_tokens,
        } => {
            app.stream_in_tokens = input_tokens;
            app.stream_out_tokens = output_tokens;
        }

        // End-of-turn: flush whatever's active, append the stats block to
        // scrollback. No horizontal-rule separator — the Stats line + a
        // blank are enough visual punctuation between turns.
        EngineEvent::Done {
            input_tokens,
            output_tokens,
        } => {
            app.flush_active();
            let elapsed = app
                .stream_start
                .map_or(0, |s| s.elapsed().as_millis() as u64);
            if input_tokens > 0 || output_tokens > 0 || elapsed > 0 {
                app.pending_blocks.push(TurnBlock::Stats {
                    in_tok: input_tokens,
                    out_tok: output_tokens,
                    elapsed_ms: elapsed,
                });
            }
            app.finish_stream();
        }

        EngineEvent::Error { message, source } => {
            app.flush_active();
            // A user-initiated cancel arrives on this channel too, but it's not
            // a failure — render the message as-is instead of prefixing
            // "Error:" so Esc reads as a clean stop, not a crash.
            let text = if source == EngineErrorSource::Cancel {
                message
            } else {
                format!("Error: {message}")
            };
            app.pending_blocks.push(TurnBlock::System { text });
            app.finish_stream();
        }

        EngineEvent::Compacted { before, after } => {
            app.flush_active();
            app.pending_blocks.push(TurnBlock::System {
                text: format!("↓ auto-compacted: {before} → {after} messages"),
            });
        }
        EngineEvent::ContextUsage {
            used_tokens,
            window_tokens,
        } => {
            app.context_used_tokens = used_tokens;
            app.context_window_tokens = window_tokens;
        }
        EngineEvent::SessionSaved { session_id } => {
            app.session_id = Some(session_id);
        }
        EngineEvent::SessionCleared => {
            app.session_id = None;
        }

        // Interactive approval request. Stash the prompt on App; the TUI
        // renders the y/n overlay and the key handler fires back an
        // EngineOp::ApprovalResponse once the user answers.
        EngineEvent::ApprovalRequest {
            approval_id,
            tool_name,
            args_summary,
        } => {
            app.approval_prompt = Some(crate::app::ApprovalPrompt {
                approval_id,
                tool_name,
                args_summary,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_app() -> App {
        App::new(
            "test:model".to_string(),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            Vec::new(),
        )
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

    #[tokio::test]
    async fn clear_suppression_ignores_old_turn_events_until_session_cleared() {
        let mut app = test_app();
        app.start_stream();
        app.suppress_engine_events_until_session_cleared = true;

        handle_engine_event(
            &mut app,
            EngineEvent::TextDelta {
                data: "old answer".to_string(),
            },
        )
        .await;
        handle_engine_event(
            &mut app,
            EngineEvent::Done {
                input_tokens: 10,
                output_tokens: 5,
            },
        )
        .await;
        handle_engine_event(
            &mut app,
            EngineEvent::SessionSaved {
                session_id: "old-session".to_string(),
            },
        )
        .await;

        assert!(app.suppress_engine_events_until_session_cleared);
        assert!(app.is_streaming);
        assert!(app.active_block.is_none());
        assert!(app.pending_blocks.is_empty());
        assert!(app.session_id.is_none());

        handle_engine_event(&mut app, EngineEvent::SessionCleared).await;

        assert!(!app.suppress_engine_events_until_session_cleared);
        assert!(!app.is_streaming);
        assert!(app.session_id.is_none());
    }
}
