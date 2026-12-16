//! `/profile`: the current session's agent convention profile.

use agent::config::Profile;
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};
use super::permissions::{plan, SettingAsk};

/// `/profile`: open Settings › Profile. `/profile <profile>` switches the
/// convention profile: the session takes it at once (the next model request
/// reads that profile's instruction files and skills, mid-turn included) and
/// it is saved as the configured default, so a new session starts with it.
pub(crate) async fn profile(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    match plan::profile(arg) {
        SettingAsk::Open { .. } => super::info::open(app, SettingsTab::Profile, None),
        SettingAsk::Set { value } => set_profile(app, op_tx, value).await,
        SettingAsk::Notice(words) => sys_msg(app, words),
        SettingAsk::Error(words) => error_msg(app, words),
    }
}

/// Switch the current session to `profile` and make it the configured
/// default. Shared by `/profile` and the picker, so both read the
/// same in the transcript. The palette then lists that profile's skills.
pub(crate) async fn set_profile(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, profile: Profile) {
    // The palette refresh below waits for the agent, which answers at once
    // unless a rebuild is in flight; a turn never blocks it.
    if let Some(label) = app.config_change_blocker() {
        sys_msg(app, plan::profile_waiting(label));
        return;
    }
    if !app.request_profile(op_tx, profile).await {
        error_msg(app, "The agent is not running; the profile is unchanged.");
        return;
    }
    super::dispatch::refresh_agent_commands(app, op_tx).await;
    app.save_profile(op_tx, profile).await;
    // One line (§9.9): saved, and what the profile reads.
    sys_msg(app, plan::profile_message(profile));
}

/// After a session boundary, which returns the session to the configured
/// profile: when it had chosen another (`had_profile`), list the configured
/// profile's skills in the palette again. Skipped while a rebuild is in
/// flight, whose own `SlashCommandsUpdated` follows.
pub(crate) async fn after_boundary(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    had_profile: bool,
) {
    if had_profile && app.config_change_blocker().is_none() {
        super::dispatch::refresh_agent_commands(app, op_tx).await;
    }
}
