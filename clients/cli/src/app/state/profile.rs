//! The current session's convention profile.
//!
//! The profile is a live setting the agent itself declares
//! (`agent::PROFILE_SETTING`). The TUI asks for a change with
//! `AgentOp::SetSessionSetting`, applied at once (the next model request
//! reads the new profile's instruction files and skills, mid-turn included),
//! and shows what the agent confirms (`SessionSettingChanged`); a session
//! that chose nothing uses the configured default. A change never writes the
//! config: saving a new default is the explicit `--save` (or `ctrl+s` in
//! the sheet).

use agent::config::Profile;
use agent::{AgentOp, PROFILE_SETTING};
use tokio::sync::mpsc;

use crate::app::App;

impl App {
    /// The profile the current session uses: its own choice, else the
    /// configured default.
    pub(crate) fn profile(&self) -> Profile {
        self.session_value(PROFILE_SETTING, Profile::parse, || {
            self.settings.session_profile
        })
        .unwrap_or_else(|| self.settings.config.profile())
    }

    /// Ask the agent to switch the current session to `profile`. Before the
    /// first turn the session id is reserved here, so the choice lands on the
    /// session that turn uses. Returns whether the agent accepted the request.
    pub(crate) async fn request_profile(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        profile: Profile,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        // The answer comes back as `SessionSettingChanged`; every profile is
        // a value of the setting, so the reply itself is not awaited here.
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: PROFILE_SETTING.to_string(),
                value: profile.as_str().to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `profile` the configured default: write it to the global config
    /// and hand the agent the new config, so later sessions start in it.
    pub(crate) async fn save_profile(&mut self, op_tx: &mpsc::Sender<AgentOp>, profile: Profile) {
        self.persist_config("profile", |cfg| cfg.set_profile(profile));
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
    }
}
