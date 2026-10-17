//! `/mode` (alias `/permissions`), `/effort` and `/thinking`: the permission
//! mode, the reasoning effort level, and whether the model thinks at all.

use agent::AgentOp;
use capability_permission::Mode;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};

pub(super) use agent::commands::plan::{self, Ask};
use agent::commands::split_save_flag;
use agent::present::{self, Setting};

/// `/effort`: open Settings › Effort. `/effort <level>` switches the current
/// session's reasoning effort for the selected provider, applied by the
/// agent at once (the next model request carries it, mid-turn included) and
/// never written to the config. `--save` also makes it the configured
/// default; `/effort --save` alone saves the current one. What a typed line
/// asks is `agent::commands::plan::effort`'s, the same for every frontend.
pub(crate) async fn effort(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let current = app.effort_level();
    let blocker = app.config_change_blocker();
    let state = plan::EffortState {
        model: app.settings.model.as_ref(),
        cfg: &app.settings.config,
        current: &current,
        blocker,
    };
    match plan::effort(arg, &state) {
        Ask::Open { .. } => super::info::open(app, SettingsTab::Effort, None),
        Ask::Set { value, save } => set_effort(app, op_tx, value, save).await,
        Ask::Notice(words) => sys_msg(app, words),
        Ask::Error(words) => error_msg(app, words),
    }
}

/// Switch the current session's effort to `level` and, with `save`, make it
/// the configured default for the selected provider. Shared by `/effort`
/// and its tab, so both read the same in the transcript.
pub(crate) async fn set_effort(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    level: &str,
    save: bool,
) {
    let current = app.effort_level();
    let blocker = app.config_change_blocker();
    let state = plan::EffortState {
        model: app.settings.model.as_ref(),
        cfg: &app.settings.config,
        current: &current,
        blocker,
    };
    let level = match plan::check_effort(level, &state) {
        Ok(level) => level,
        Err(refusal) => return refuse(app, refusal),
    };
    let Some(provider) = app
        .settings
        .model
        .as_ref()
        .map(|model| model.provider.clone())
    else {
        return;
    };
    if !app.request_effort(op_tx, level).await {
        error_msg(app, "The agent is not running; the effort is unchanged.");
        return;
    }
    let thinking_off = app.thinking_state().as_deref() == Some("off");
    if save {
        app.save_effort(op_tx, &provider, level).await;
    }
    sys_msg(
        app,
        plan::effort_message(level, provider.as_str(), save, thinking_off),
    );
}

/// `/thinking`: open Settings › Effort. `/thinking on` and `/thinking off`
/// turn the current session's thinking on or off for the selected provider,
/// applied by the agent at once and never written to the config; the effort
/// level is kept and applies again when thinking is on. `--save` also makes
/// it the configured default. Where the engine has no independent thinking
/// switch it says so, rather than map `on` or `off` onto an effort level.
pub(crate) async fn thinking(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let current = app.thinking_state();
    let state = thinking_state(app, current.as_deref());
    match plan::thinking(arg, &state) {
        // Open on the Thinking group's chosen row where there is one.
        Ask::Open { focus } => super::info::open(app, SettingsTab::Effort, focus.as_deref()),
        Ask::Set { value, save } => set_thinking(app, op_tx, value, save).await,
        Ask::Notice(words) => sys_msg(app, words),
        Ask::Error(words) => error_msg(app, words),
    }
}

/// What `/thinking` reads of the session.
fn thinking_state<'a>(app: &'a App, current: Option<&'a str>) -> plan::ThinkingState<'a> {
    plan::ThinkingState {
        has_model: app.settings.model.is_some(),
        current,
        has_switch: app.has_thinking_switch(),
        blocker: app.config_change_blocker(),
    }
}

/// Turn the current session's thinking `on` or `off` and, with `save`, make
/// it the configured default for the selected provider. Shared by
/// `/thinking` and its tab, so both read the same in the transcript.
pub(crate) async fn set_thinking(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    state: &str,
    save: bool,
) {
    let Some(provider) = app
        .settings
        .model
        .as_ref()
        .map(|model| model.provider.clone())
    else {
        return;
    };
    let current = app.thinking_state();
    if let Err(refusal) = plan::check_thinking(&thinking_state(app, current.as_deref())) {
        return refuse(app, refusal);
    }
    if !app.request_thinking(op_tx, state).await {
        error_msg(app, "The agent is not running; thinking is unchanged.");
        return;
    }
    if save {
        app.save_thinking(op_tx, &provider, state).await;
    }
    sys_msg(app, plan::thinking_message(state, provider.as_str(), save));
}

/// Say why a change was refused.
fn refuse(app: &mut App, refusal: plan::Refusal) {
    match refusal {
        plan::Refusal::Silent => {}
        plan::Refusal::Notice(words) => sys_msg(app, words),
        plan::Refusal::Error(words) => error_msg(app, words),
    }
}

/// `/mode`: open Settings › Permissions. `/mode <mode>|cycle` switches the
/// current session only, applied by the agent at once (mid-turn included)
/// and never written to the config. `--save` also makes the mode the
/// configured default; `/mode --save` alone saves the current one.
pub(crate) async fn mode(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        super::info::open(app, SettingsTab::Permissions, None);
        return;
    }
    let current = app.permission_mode();
    let mode = match words.as_slice() {
        [] => Some(current),
        [word] if word.eq_ignore_ascii_case("cycle") => Some(current.next()),
        [word] => Mode::parse(word),
        _ => None,
    };
    let Some(mode) = mode else {
        let mut names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.as_str()).collect();
        names.push("cycle");
        error_msg(
            app,
            present::unknown_setting(Setting::Mode, &words.join(" "), None, &names),
        );
        return;
    };
    set_permission_mode(app, op_tx, mode, save).await;
}

/// Switch the current session to `mode` and, with `save`, make it the
/// configured default. Shared by `/mode` and its tab, so both read the same
/// in the transcript.
pub(crate) async fn set_permission_mode(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    mode: Mode,
    save: bool,
) {
    // Saving writes the config and rebuilds the agent, so it waits for any
    // rebuild already in flight. A session-only change never does: switching
    // a runaway turn out of `bypass` must not queue behind anything.
    if save {
        if let Some(label) = app.config_change_blocker() {
            sys_msg(
                app,
                format!("Still waiting for {label}; cannot save the permission mode yet."),
            );
            return;
        }
    }
    if !app.request_permission_mode(op_tx, mode).await {
        error_msg(
            app,
            "The agent is not running; the permission mode is unchanged.",
        );
        return;
    }
    let message = if save {
        app.save_permission_mode(op_tx, mode).await;
        present::saved_as_default(Setting::Mode, mode.as_str(), None)
    } else {
        present::for_this_session(Setting::Mode, mode.as_str())
    };
    sys_msg(app, message);
}
