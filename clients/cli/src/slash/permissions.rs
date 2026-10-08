//! `/mode` (alias `/permissions`), `/effort` and `/thinking`: the permission
//! mode, the reasoning effort level, and whether the model thinks at all.

use agent::AgentOp;
use capability_permission::Mode;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};

pub(super) use agent::commands::split_save_flag;
use agent::present::{self, Setting};

/// `/effort`: open Settings › Effort. `/effort <level>` switches the current
/// session's reasoning effort for the selected provider, applied by the
/// agent at once (the next model request carries it, mid-turn included) and
/// never written to the config. `--save` also makes it the configured
/// default; `/effort --save` alone saves the current one.
pub(crate) async fn effort(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        super::info::open(app, SettingsTab::Effort, None);
        return;
    }
    // Effort is per provider, and the selection carries its provider: no
    // selection means there is nothing to configure.
    let Some(provider) = app
        .settings
        .model
        .as_ref()
        .map(|model| model.provider.clone())
    else {
        sys_msg(
            app,
            "Choose a model first with /model: the effort levels are its provider's.",
        );
        return;
    };
    // Checked before validating: while a rebuild is pending, `levels` may be
    // the outgoing provider's, not the one the agent will check against.
    if effort_change_blocked(app) {
        return;
    }
    if agent::effort_ignored(&app.settings.config, &provider) {
        error_msg(app, present::EFFORT_IGNORED);
        return;
    }
    let levels: Vec<&'static str> = agent::effort_level_names(&app.settings.config, &provider);
    let current = app.effort_level();
    let requested = match words.as_slice() {
        [] => Some(current.as_str()),
        [word] => Some(*word),
        _ => None,
    };
    // Validate against THIS provider's levels, so `max` is rejected on
    // OpenAI rather than silently clamped.
    let level =
        requested.and_then(|requested| levels.iter().find(|l| l.eq_ignore_ascii_case(requested)));
    let Some(&level) = level else {
        error_msg(
            app,
            present::unknown_setting(
                Setting::Effort,
                &words.join(" "),
                Some(provider.as_str()),
                &levels,
            ),
        );
        return;
    };
    set_effort(app, op_tx, level, save).await;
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
    let Some(provider) = app
        .settings
        .model
        .as_ref()
        .map(|model| model.provider.clone())
    else {
        return;
    };
    if effort_change_blocked(app) {
        return;
    }
    if agent::effort_ignored(&app.settings.config, &provider) {
        error_msg(app, present::EFFORT_IGNORED);
        return;
    }
    // The tab's levels may be an earlier model's: check against the
    // provider in use, as `/effort <level>` does.
    let levels = agent::effort_level_names(&app.settings.config, &provider);
    if !levels.contains(&level) {
        error_msg(
            app,
            present::unknown_setting(Setting::Effort, level, Some(provider.as_str()), &levels),
        );
        return;
    }
    if !app.request_effort(op_tx, level).await {
        error_msg(app, "The agent is not running; the effort is unchanged.");
        return;
    }
    let thinking_off = app.thinking_state().as_deref() == Some("off");
    let message = if save {
        app.save_effort(op_tx, &provider, level).await;
        saved_effort_notice(level, &provider)
    } else {
        present::for_this_session(Setting::Effort, level)
    };
    // Stored while thinking is off, and used again when it is on.
    let message = if thinking_off {
        present::applies_when_thinking_is_on(&message)
    } else {
        message
    };
    sys_msg(app, message);
}

/// `/thinking`: open Settings › Effort. `/thinking on` and `/thinking off`
/// turn the current session's thinking on or off for the selected provider,
/// applied by the agent at once and never written to the config; the effort
/// level is kept and applies again when thinking is on. `--save` also makes
/// it the configured default. Where the engine has no independent thinking
/// switch it says so, rather than map `on` or `off` onto an effort level.
pub(crate) async fn thinking(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        // Open on the Thinking group's chosen row where there is one.
        let focus = app
            .thinking_state()
            .map(|state| format!("thinking:{state}"));
        super::info::open(app, SettingsTab::Effort, focus.as_deref());
        return;
    }
    if app.settings.model.is_none() {
        sys_msg(
            app,
            "Choose a model first with /model: thinking is its engine's.",
        );
        return;
    }
    if reasoning_change_blocked(app, "thinking") {
        return;
    }
    let current = app.thinking_state();
    let requested = match words.as_slice() {
        [] => current.as_deref(),
        [word] => Some(*word),
        _ => None,
    };
    let state = requested.and_then(|requested| {
        ["on", "off"]
            .into_iter()
            .find(|state| state.eq_ignore_ascii_case(requested))
    });
    let Some(state) = state else {
        // No state given and no switch to read, or a word that is neither.
        if requested.is_none() && !app.has_thinking_switch() {
            error_msg(app, present::THINKING_UNSUPPORTED);
        } else {
            error_msg(
                app,
                present::unknown_setting(Setting::Thinking, &words.join(" "), None, &["on", "off"]),
            );
        }
        return;
    };
    set_thinking(app, op_tx, state, save).await;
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
    if reasoning_change_blocked(app, "thinking") {
        return;
    }
    // There is a thinking switch only where the engine's profile records an
    // off switch; anywhere else this says so instead of picking an effort
    // level for `on` or `off`.
    if !app.has_thinking_switch() {
        error_msg(app, present::THINKING_UNSUPPORTED);
        return;
    }
    if !app.request_thinking(op_tx, state).await {
        error_msg(app, "The agent is not running; thinking is unchanged.");
        return;
    }
    let message = if save {
        app.save_thinking(op_tx, &provider, state).await;
        present::saved_as_default(Setting::Thinking, state, Some(provider.as_str()))
    } else {
        present::for_this_session(Setting::Thinking, state)
    };
    sys_msg(app, message);
}

/// The notice `/effort <level> --save` prints (§9.9): the level and the
/// provider it is saved for.
pub(crate) fn saved_effort_notice(level: &str, provider: &agent::ProviderName) -> String {
    present::saved_as_default(Setting::Effort, level, Some(provider.as_str()))
}

/// Whether an effort change must wait for a rebuild in flight, saying so in
/// the transcript. The valid levels and the `effort.<provider>` slot the agent
/// stores a level under both follow the provider it is rebuilding for, which
/// the TUI learns only from the reply; checking against the outgoing one
/// could report success for a level the agent then rejects, or file an
/// accepted one under the wrong provider. A turn never blocks it: only a
/// model, config or MCP rebuild does, so mid-turn changes still apply.
fn effort_change_blocked(app: &mut App) -> bool {
    reasoning_change_blocked(app, "effort")
}

/// [`effort_change_blocked`] for the setting `noun` (`effort` or `thinking`).
fn reasoning_change_blocked(app: &mut App, noun: &str) -> bool {
    let Some(label) = app.config_change_blocker() else {
        return false;
    };
    sys_msg(
        app,
        format!("Still waiting for {label}; the {noun} is unchanged."),
    );
    true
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
