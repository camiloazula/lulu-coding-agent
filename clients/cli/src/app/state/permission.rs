//! The current session's permission mode.
//!
//! The mode is a live setting of the session, held by the agent. The TUI
//! asks for a change with `AgentOp::SetSessionSetting` and shows what the
//! agent confirms (`SessionSettingChanged`); a session that chose nothing
//! runs at the configured default. A change is also saved as the default
//! ([`App::save_permission_mode`]), so a new session starts in it.

use agent::AgentOp;
use capability_permission::{Mode, PermissionConfigExt, MODE_SETTING};
use tokio::sync::mpsc;

use crate::app::App;

/// Why the mode was not saved as the default: a rebuild is in flight, and
/// the save waits for it. `waiting` names it, as the status line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SaveWaits {
    pub(crate) waiting: &'static str,
}

impl App {
    /// The mode the current session runs in: its own choice, else the
    /// configured default.
    pub(crate) fn permission_mode(&self) -> Mode {
        self.session_value(MODE_SETTING, Mode::parse, || {
            self.settings.session_permission_mode
        })
        .unwrap_or_else(|| self.settings.config.default_permission_mode())
    }

    /// Ask the agent to switch the current session to `mode`. It applies at
    /// once, mid-turn included, from the next tool call; the status row
    /// follows when the agent confirms. Before the first turn the session id
    /// is reserved here, so the choice lands on the session that turn uses.
    /// Returns whether the agent accepted the request.
    pub(crate) async fn request_permission_mode(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        mode: Mode,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        // The answer comes back as `SessionSettingChanged`; a valid `Mode`
        // is never rejected, so the reply itself is not awaited here.
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: MODE_SETTING.to_string(),
                value: mode.as_str().to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `mode` the configured default: write it to the global config and
    /// hand the agent the new config, so later sessions start in it. Saving
    /// rebuilds the agent, so it waits for a rebuild already in flight: then
    /// nothing is saved and the error names what it waits for. The session's
    /// own switch never waits (`request_permission_mode`): taking a runaway
    /// turn out of `bypass` must not queue behind anything.
    pub(crate) async fn save_permission_mode(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        mode: Mode,
    ) -> Result<(), SaveWaits> {
        if let Some(waiting) = self.config_change_blocker() {
            return Err(SaveWaits { waiting });
        }
        self.persist_config("permission mode", |cfg| {
            cfg.set_permission_mode(mode.as_str());
        });
        self.refresh_agent_config(op_tx).await;
        Ok(())
    }

    /// `shift+tab`: the next mode in the cycle, for this session at once and
    /// saved as the default, so a new session starts in it. No transcript
    /// row per press: the status row shows the mode once the agent confirms
    /// it. The notice comes back only when the save has to wait for a rebuild
    /// in flight.
    pub(crate) async fn cycle_permission_mode(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
    ) -> Option<String> {
        let next = self.permission_mode().next();
        if !self.request_permission_mode(op_tx, next).await {
            return None;
        }
        let SaveWaits { waiting } = self.save_permission_mode(op_tx, next).await.err()?;
        Some(agent::present::for_this_session_only(
            agent::present::SessionSetting::Mode,
            next.as_str(),
            waiting,
        ))
    }

    /// Record a live-setting change the agent confirmed: the mode, the
    /// reasoning effort or the profile. Only the current session's are shown;
    /// other sessions' changes are not ours.
    pub(crate) fn session_setting_changed(&mut self, session_id: &str, name: &str, value: &str) {
        // The session a pending load switches to, named while no turn runs
        // (`session_for_turn`): kept for when it lands.
        let streaming = self.turn.is_streaming;
        if let Some(loading) = self
            .pending_reply
            .loading
            .as_mut()
            .filter(|loading| !streaming && loading.id == session_id)
        {
            loading.settings.push((name.to_string(), value.to_string()));
            return;
        }
        if self.session_id.as_deref() != Some(session_id) {
            return;
        }
        if name == MODE_SETTING {
            self.settings.session_permission_mode = Mode::parse(value);
        } else if name == agent::EFFORT_SETTING {
            self.effort_changed(value);
        } else if name == agent::THINKING_SETTING {
            self.thinking_changed(value);
        } else if name == agent::PROFILE_SETTING {
            self.settings.session_profile = agent::config::Profile::parse(value);
        }
    }

    /// A session boundary: the agent dropped the session's settings, so the
    /// mode, the effort and the profile are the configured defaults again,
    /// and no problem waits on `enter`.
    pub(crate) fn reset_session_settings(&mut self) {
        self.settings.session_permission_mode = None;
        self.settings.session_effort.clear();
        self.settings.session_thinking.clear();
        self.settings.session_profile = None;
        // Another session's problem is not this one's to redo.
        self.turn.redo = None;
    }
}
