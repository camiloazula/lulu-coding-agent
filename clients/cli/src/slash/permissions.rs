//! `/mode` (alias `/permissions`) and `/effort` (alias `/thinking`).

use agent::AgentOp;
use capability_permission::Mode;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};

/// The flag that also makes the chosen mode, effort or profile the configured
/// default.
pub(crate) const SAVE_FLAG: &str = "--save";

/// `arg`'s words without [`SAVE_FLAG`], and whether it was given.
pub(super) fn split_save_flag(arg: &str) -> (Vec<&str>, bool) {
    let (flags, words): (Vec<&str>, Vec<&str>) = arg
        .split_whitespace()
        .partition(|word| word.eq_ignore_ascii_case(SAVE_FLAG));
    (words, !flags.is_empty())
}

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
    let Some(provider) = app.settings.model.as_ref().map(|model| model.provider) else {
        sys_msg(
            app,
            "Choose a model first with /model: the effort levels are its provider's.",
        );
        return;
    };
    let levels: Vec<&'static str> = agent::providers::effort_level_names(provider);
    // Checked before validating: while a rebuild is pending, `levels` may be
    // the outgoing provider's, not the one the agent will check against.
    if effort_change_blocked(app) {
        return;
    }
    let current = app.thinking_level();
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
            format!(
                "Unknown effort '{arg}' for {}. Use one of: {} \
                 (add {SAVE_FLAG} to make it the default)",
                provider.as_str(),
                levels.join(", ")
            ),
        );
        return;
    };
    set_thinking(app, op_tx, level, save).await;
}

/// Switch the current session's effort to `level` and, with `save`, make it
/// the configured default for the selected provider. Shared by `/effort`
/// and its tab, so both read the same in the transcript.
pub(crate) async fn set_thinking(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    level: &str,
    save: bool,
) {
    let Some(provider) = app.settings.model.as_ref().map(|model| model.provider) else {
        return;
    };
    if effort_change_blocked(app) {
        return;
    }
    // The tab's levels may be an earlier model's: check against the
    // provider in use, as `/effort <level>` does.
    let levels = agent::providers::effort_level_names(provider);
    if !levels.contains(&level) {
        error_msg(
            app,
            format!(
                "Unknown effort '{level}' for {}. Use one of: {}",
                provider.as_str(),
                levels.join(", ")
            ),
        );
        return;
    }
    if !app.request_effort(op_tx, level).await {
        error_msg(app, "The agent is not running; the effort is unchanged.");
        return;
    }
    let message = if save {
        app.save_effort(op_tx, provider, level).await;
        saved_effort_notice(level, provider)
    } else {
        format!("Effort is {level} for this session")
    };
    sys_msg(app, message);
}

/// The notice `/effort <level> --save` prints (§9.9): the level and the
/// provider it is saved for.
pub(crate) fn saved_effort_notice(level: &str, provider: agent::Provider) -> String {
    format!("Saved as default: effort {level} for {}", provider.as_str())
}

/// Whether an effort change must wait for a rebuild in flight, saying so in
/// the transcript. The valid levels and the `effort.<provider>` slot the agent
/// stores a level under both follow the provider it is rebuilding for, which
/// the TUI learns only from the reply; checking against the outgoing one
/// could report success for a level the agent then rejects, or file an
/// accepted one under the wrong provider. A turn never blocks it: only a
/// model, config or MCP rebuild does, so mid-turn changes still apply.
fn effort_change_blocked(app: &mut App) -> bool {
    let Some(label) = app.config_change_blocker() else {
        return false;
    };
    sys_msg(
        app,
        format!("Still waiting for {label}; the effort is unchanged."),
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
        let names = Mode::ALL
            .iter()
            .map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        error_msg(
            app,
            format!(
                "Unknown permission mode: {arg}. Use one of: {names}, cycle \
                 (add {SAVE_FLAG} to make it the default)"
            ),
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
        format!("Saved as default: permission mode {}", mode.as_str())
    } else {
        format!("Permission mode is {} for this session", mode.as_str())
    };
    sys_msg(app, message);
}
