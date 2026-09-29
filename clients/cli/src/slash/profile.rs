//! `/profile`: the current session's agent convention profile.

use agent::config::Profile;
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};
use super::permissions::{split_save_flag, SAVE_FLAG};

/// `/profile`: open Settings › Profile. `/profile <profile>` switches the current
/// session, applied by the agent at once (the next model request reads that
/// profile's instruction files and skills, mid-turn included) and never
/// written to the config. `--save` also makes it the configured default;
/// `/profile --save` alone saves the current one.
pub(crate) async fn profile(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        super::info::open(app, SettingsTab::Profile, None);
        return;
    }
    let profile = match words.as_slice() {
        [] => Some(app.profile()),
        [word] => Profile::parse(word),
        _ => None,
    };
    let Some(profile) = profile else {
        let names = Profile::ALL
            .iter()
            .map(|profile| profile.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        error_msg(
            app,
            format!(
                "Unknown profile: {arg}. Use one of: {names} (add {SAVE_FLAG} to make it the default)"
            ),
        );
        return;
    };
    set_profile(app, op_tx, profile, save).await;
}

/// Switch the current session to `profile` and, with `save`, make it the
/// configured default. Shared by `/profile` and the picker, so both read the
/// same in the transcript. The palette then lists that profile's skills.
pub(crate) async fn set_profile(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    profile: Profile,
    save: bool,
) {
    // The palette refresh below waits for the agent, which answers at once
    // unless a rebuild is in flight; a turn never blocks it.
    if let Some(label) = app.config_change_blocker() {
        sys_msg(
            app,
            format!("Still waiting for {label}; the profile is unchanged."),
        );
        return;
    }
    if !app.request_profile(op_tx, profile).await {
        error_msg(app, "The agent is not running; the profile is unchanged.");
        return;
    }
    super::dispatch::refresh_agent_commands(app, op_tx).await;
    let message = if save {
        app.save_profile(op_tx, profile).await;
        format!("Saved as default: profile {}", profile.as_str())
    } else {
        format!("Profile is {} for this session", profile.as_str())
    };
    // One line (§9.9): what the profile reads.
    sys_msg(
        app,
        format!(
            "{message}; it reads {} and the skills in {}",
            profile.instruction_files().join(", "),
            profile.skill_roots().join(", ")
        ),
    );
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
