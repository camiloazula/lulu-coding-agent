//! The agent's events, routed: what is a turn's goes to the prompt that
//! runs, what is state is applied where it arrives.

use std::sync::Arc;

use super::super::{
    available_commands, merge_command_lists, mpsc, AcpState, ActiveSession, AgentEvent,
    AvailableCommandsUpdate, Mode, SessionNotification, SessionSettings, SessionUpdate,
    SlashCommandSpec, StdMutex,
};

/// Drain the agent continuously, even when the ACP client is issuing only
/// local commands. State-only events are applied or discarded here; turn
/// events are forwarded to the prompt consumer. Without this pump, repeated
/// model/config commands can fill the agent's bounded event channel before a
/// reply is sent and deadlock both sides.
pub(crate) async fn route_agent_events(
    mut agent_rx: mpsc::Receiver<AgentEvent>,
    turn_tx: mpsc::Sender<AgentEvent>,
    commands: Arc<StdMutex<Vec<SlashCommandSpec>>>,
    active_session: Arc<StdMutex<Option<ActiveSession>>>,
    session_settings: SessionSettings,
    state: std::sync::Weak<AcpState>,
) {
    while let Some(event) = agent_rx.recv().await {
        if turn_tx.is_closed() {
            break;
        }
        match event {
            // A session's mode, as the agent confirmed it, possibly mid-turn:
            // what that session's mode picker and `/permissions` report,
            // unless a later change or a boundary already superseded it.
            AgentEvent::SessionSettingChanged {
                session_id,
                name,
                value,
                ..
            } if name == capability_permission::MODE_SETTING => {
                session_settings.routed(&session_id, Mode::from_config_str(&value));
            }
            // A new default reached the agent, and a session that chose
            // nothing kept what it ran at: the editor keeps showing that.
            AgentEvent::SessionSettingKept {
                session_id,
                name,
                value,
                provider,
            } => {
                session_settings.kept(&session_id, &name, &value, provider.as_ref());
                if let Some(state) = state.upgrade() {
                    state.announce_changed_options();
                }
            }
            // The session's boundary ran in the agent: what was kept for it
            // before is gone, however late its event came.
            AgentEvent::SessionReset { session_id } => {
                session_settings.reset_routed(&session_id);
            }
            AgentEvent::SlashCommandsUpdated {
                commands: agent_commands,
            } => {
                let merged = merge_command_lists(agent_commands);
                if let Ok(mut known) = commands.lock() {
                    known.clone_from(&merged);
                }
                advertise_live_commands(&active_session, &merged);
            }
            // The gauge is refreshed when the agent learns something about
            // the model's server (a window, a detected engine): what the
            // editor is offered may follow, a `thinking` option for one.
            AgentEvent::ContextUsage { .. } => {
                if let Some(state) = state.upgrade() {
                    state.announce_changed_options();
                }
            }
            // The turn's events go to it; the rest (`is_turn_event` says why
            // each) have no ACP wire equivalent here: other live settings too,
            // since the effort is recorded from the agent's reply to the
            // change, under its provider.
            event => {
                if is_turn_event(&event) && turn_tx.send(event).await.is_err() {
                    break;
                }
            }
        }
    }
}

pub(crate) fn advertise_live_commands(
    active_session: &StdMutex<Option<ActiveSession>>,
    commands: &[SlashCommandSpec],
) {
    let active = active_session.lock().ok().and_then(|active| active.clone());
    let Some(active) = active else {
        return;
    };
    let update = SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(
        available_commands(commands),
    ));
    if let Err(error) = active
        .client
        .send_notification(SessionNotification::new(active.id, update))
    {
        tracing::warn!(error = %error, "failed to advertise refreshed ACP commands");
    }
}

/// Whether `event` belongs to the turn in flight, which the router forwards
/// to it. Every variant is named, so a new one fails to compile here until it
/// is placed.
pub(crate) fn is_turn_event(event: &AgentEvent) -> bool {
    match event {
        AgentEvent::TextDelta { .. }
        | AgentEvent::ThinkingDelta { .. }
        | AgentEvent::DraftRejected { .. }
        | AgentEvent::TurnIncomplete { .. }
        | AgentEvent::ToolStart { .. }
        // A gate rewrote a started call: the step is renamed in the turn.
        | AgentEvent::ToolArgsRewritten { .. }
        | AgentEvent::ToolEnd { .. }
        // A compaction inside the turn is relayed as its notice.
        | AgentEvent::Compacted { .. }
        | AgentEvent::Compacting
        // So is a silent cut, a thinking cut-off and a repeating reply.
        | AgentEvent::PromptCut { .. }
        | AgentEvent::ThinkingCut { .. }
        | AgentEvent::ThinkingRepeat { .. }
        | AgentEvent::RepeatCut { .. }
        // A request's boundaries reach the turn's reducer, which sends
        // nothing for them.
        | AgentEvent::RequestStart { .. }
        | AgentEvent::RequestEnd { .. }
        // So do lulu's own message to the model and what a request was shed
        // of: the trace's, with nothing on the wire.
        | AgentEvent::Nudged { .. }
        | AgentEvent::Shed { .. }
        | AgentEvent::ApprovalRequest { .. }
        | AgentEvent::Done { .. }
        | AgentEvent::TurnIdle
        | AgentEvent::Error { .. } => true,
        // Gauges with no ACP wire equivalent: the token count and the
        // context meter.
        AgentEvent::UsageUpdate { .. } | AgentEvent::ContextUsage { .. } => false,
        // The lines a running command has printed: the editor shows the step
        // once, when it ends, with the result.
        AgentEvent::ToolProgress { .. } => false,
        // A call still being written: ACP cannot take back a tool call it
        // announced, and the run may discard this one before it runs. Its
        // `ToolStart` announces it once it is whole and dispatched.
        AgentEvent::ToolCalling { .. } => false,
        // A slow hook's word is the live line's phase; ACP has no live line.
        AgentEvent::HookRunning { .. } => false,
        // A quiet stream is the live line's phase too; ACP has none.
        AgentEvent::StreamQuiet { .. } => false,
        // Persistence and boundaries: the editor names its own session.
        AgentEvent::SessionSaved { .. } | AgentEvent::SessionCleared => false,
        // The router answers these itself, turn or no turn.
        AgentEvent::SlashCommandsUpdated { .. }
        | AgentEvent::SessionSettingChanged { .. }
        | AgentEvent::SessionSettingKept { .. }
        | AgentEvent::SessionReset { .. } => false,
        // A frontend's own list (the app's Changes tab); ACP sends no such thing.
        AgentEvent::WorkingSetChanged { .. } => false,
        // A rebuild's model and tools: sent between turns (a switch asked
        // during a turn waits for its end), so never a turn's. ACP sends
        // nothing for them.
        AgentEvent::ModelChanged { .. } | AgentEvent::ToolsChanged { .. } => false,
    }
}

/// After a turn's `terminal_event` event, read up to its `TurnIdle`: an `Error` is
/// followed by the turn's `TurnIdle`, which must not reach the next prompt.
pub(crate) async fn await_idle(terminal_event: &AgentEvent, rx: &mut mpsc::Receiver<AgentEvent>) {
    if matches!(terminal_event, AgentEvent::TurnIdle) {
        return;
    }
    while let Some(event) = rx.recv().await {
        if matches!(event, AgentEvent::TurnIdle) {
            return;
        }
        tracing::debug!(?event, "dropping an event after the turn's error");
    }
}

pub(crate) fn is_terminal_event(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnIdle | AgentEvent::Error { .. })
}
