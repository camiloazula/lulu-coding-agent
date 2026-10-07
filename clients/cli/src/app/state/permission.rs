//! The current session's permission mode.
//!
//! The mode is a live setting of the session, held by the agent. The TUI
//! asks for a change with `AgentOp::SetSessionSetting` and shows what the
//! agent confirms (`SessionSettingChanged`); a session that chose nothing
//! runs at the configured default. A change never writes the config: saving
//! a new default is the explicit `--save` (or `ctrl+s` in the sheet).

use agent::AgentOp;
use capability_permission::{Mode, PermissionConfigExt, MODE_SETTING};
use tokio::sync::mpsc;

use crate::app::App;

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
    /// once, mid-turn included, from the next tool call; the status bar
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
    /// hand the agent the new config, so later sessions start in it.
    pub(crate) async fn save_permission_mode(&mut self, op_tx: &mpsc::Sender<AgentOp>, mode: Mode) {
        self.persist_config("permission mode", |cfg| {
            cfg.set_permission_mode(mode.as_str());
        });
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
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
