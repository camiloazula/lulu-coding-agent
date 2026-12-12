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
mod tests;
