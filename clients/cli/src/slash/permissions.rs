//! `/mode` (alias `/permissions`), `/effort` and `/thinking`: the permission
//! mode, the reasoning effort level, and whether the model thinks at all.

use agent::AgentOp;
use capability_permission::Mode;
use tokio::sync::mpsc;

use crate::app::config_state::SaveWaits;
use crate::app::App;
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};

pub(super) use agent::commands::plan::{self, SettingAsk};
use agent::present::{self, SessionSetting};

/// `/effort`: open Settings › Effort. `/effort <level>` switches the
/// reasoning effort for the selected provider: the session takes it at once
/// (the next model request carries it, mid-turn included) and it is saved as
/// the configured default, so a new session starts at it. What a typed line
/// asks is `agent::commands::plan::effort`'s, the same for every frontend.
pub(crate) async fn effort(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let blocker = app.config_change_blocker();
    let state = plan::EffortState {
        model: app.settings.model.as_ref(),
        cfg: &app.settings.config,
        blocker,
    };
    match plan::effort(arg, &state) {
        SettingAsk::Open { .. } => super::info::open(app, SettingsTab::Effort, None),
        SettingAsk::Set { value } => set_effort(app, op_tx, value).await,
        SettingAsk::Notice(words) => sys_msg(app, words),
        SettingAsk::Error(words) => error_msg(app, words),
    }
}

/// Switch the current session's effort to `level` and make it the configured
/// default for the selected provider. Shared by `/effort` and its tab, so
/// both read the same in the transcript.
pub(crate) async fn set_effort(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, level: &str) {
    let blocker = app.config_change_blocker();
    let state = plan::EffortState {
        model: app.settings.model.as_ref(),
        cfg: &app.settings.config,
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
    app.save_effort(op_tx, &provider, level).await;
    sys_msg(
        app,
        plan::effort_message(level, provider.as_str(), thinking_off),
    );
}

/// `/thinking`: open Settings › Effort. `/thinking on` and `/thinking off`
/// turn thinking on or off for the selected provider: the session takes it at
/// once and it is saved as the configured default; the effort level is kept
/// and applies again when thinking is on. Where the engine has no independent thinking
/// switch it says so, rather than map `on` or `off` onto an effort level.
pub(crate) async fn thinking(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let current = app.thinking_state();
    let state = thinking_state(app, current.as_deref());
    match plan::thinking(arg, &state) {
        // Open on the Thinking group's chosen row where there is one.
        SettingAsk::Open { focus } => super::info::open(app, SettingsTab::Effort, focus.as_deref()),
        SettingAsk::Set { value } => set_thinking(app, op_tx, value).await,
        SettingAsk::Notice(words) => sys_msg(app, words),
        SettingAsk::Error(words) => error_msg(app, words),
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

/// Turn the current session's thinking `on` or `off` and make it the
/// configured default for the selected provider. Shared by `/thinking` and
/// its tab, so both read the same in the transcript.
pub(crate) async fn set_thinking(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, state: &str) {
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
    app.save_thinking(op_tx, &provider, state).await;
    sys_msg(app, plan::thinking_message(state, provider.as_str()));
}

/// Say why a change was refused.
fn refuse(app: &mut App, refusal: plan::SettingRefusal) {
    match refusal {
        plan::SettingRefusal::Silent => {}
        plan::SettingRefusal::Notice(words) => sys_msg(app, words),
        plan::SettingRefusal::Error(words) => error_msg(app, words),
    }
}

/// `/mode`: open Settings › Permissions. `/mode <mode>` switches the
/// permission mode: the session takes it at once (mid-turn included) and it
/// is saved as the configured default, so a new session starts in it.
pub(crate) async fn mode(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let words: Vec<&str> = arg.split_whitespace().collect();
    if words.is_empty() {
        super::info::open(app, SettingsTab::Permissions, None);
        return;
    }
    let mode = match words.as_slice() {
        [word] => Mode::parse(word),
        _ => None,
    };
    let Some(mode) = mode else {
        let names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.as_str()).collect();
        error_msg(
            app,
            present::unknown_setting(SessionSetting::Mode, &words.join(" "), None, &names),
        );
        return;
    };
    set_permission_mode(app, op_tx, mode).await;
}

/// Switch the current session to `mode` and make it the configured default.
/// Shared by `/mode` and its tab, so both read the same in the transcript.
pub(crate) async fn set_permission_mode(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, mode: Mode) {
    if !app.request_permission_mode(op_tx, mode).await {
        error_msg(
            app,
            "The agent is not running; the permission mode is unchanged.",
        );
        return;
    }
    let message = match app.save_permission_mode(op_tx, mode).await {
        Ok(()) => present::saved_as_default(SessionSetting::Mode, mode.as_str(), None),
        Err(SaveWaits { waiting }) => {
            present::for_this_session_only(SessionSetting::Mode, mode.as_str(), waiting)
        }
    };
    sys_msg(app, message);
}
