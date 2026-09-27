//! `/permissions` and `/thinking` slash commands.

use agent::AgentOp;
use capability_permission::Mode;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::{self, ActivePanel, CommandResultTone};

use super::command_output;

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

/// `/thinking`: open the picker. `/thinking <level>` switches the current
/// session's reasoning effort for the selected provider, applied by the
/// agent at once (the next model request carries it, mid-turn included) and
/// never written to the config. `--save` also makes it the configured
/// default; `/thinking --save` alone saves the current one.
pub(crate) async fn thinking(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    // Effort is per provider, and the selection carries its provider: no
    // selection means there is nothing to configure.
    let Some(provider) = app.settings.model.as_ref().map(|model| model.provider) else {
        command_output(
            app,
            "thinking",
            None,
            CommandResultTone::Warning,
            "Assign a model first with /model before setting a thinking effort.".to_string(),
        );
        return;
    };
    let levels: Vec<&'static str> = agent::providers::effort_level_names(provider);
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        let current = app.thinking_level();
        app.panel = ActivePanel::Thinking(panels::ThinkingPanel::new(levels, &current));
        return;
    }
    // Checked before validating: while a rebuild is pending, `levels` may be
    // the outgoing provider's, not the one the agent will check against.
    if effort_change_blocked(app, arg) {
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
        command_output(
            app,
            "thinking",
            Some(arg),
            CommandResultTone::Error,
            format!(
                "Unknown thinking effort '{arg}' for {}. Use one of: {} \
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
/// the configured default for the selected provider. Shared by `/thinking`
/// and the picker, so both read the same in the transcript.
pub(crate) async fn set_thinking(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    level: &str,
    save: bool,
) {
    let Some(provider) = app.settings.model.as_ref().map(|model| model.provider) else {
        return;
    };
    if effort_change_blocked(app, level) {
        return;
    }
    if !app.request_effort(op_tx, level).await {
        command_output(
            app,
            "thinking",
            Some(level),
            CommandResultTone::Error,
            "The agent is not running; the thinking effort is unchanged.".to_string(),
        );
        return;
    }
    let message = if save {
        app.save_effort(op_tx, provider, level).await;
        format!(
            "Thinking: {level} (saved as the {} default)",
            provider.as_str()
        )
    } else {
        format!("Thinking: {level} for this session")
    };
    command_output(
        app,
        "thinking",
        Some(level),
        CommandResultTone::Success,
        message,
    );
}

/// Whether an effort change must wait for a rebuild in flight, saying so in
/// the transcript. The valid levels and the `effort.<provider>` slot the agent
/// stores a level under both follow the provider it is rebuilding for, which
/// the TUI learns only from the reply; checking against the outgoing one
/// could report success for a level the agent then rejects, or file an
/// accepted one under the wrong provider. A turn never blocks it: only a
/// model, config or MCP rebuild does, so mid-turn changes still apply.
fn effort_change_blocked(app: &mut App, arg: &str) -> bool {
    let Some(label) = app.config_change_blocker() else {
        return false;
    };
    command_output(
        app,
        "thinking",
        Some(arg),
        CommandResultTone::Warning,
        format!("Still waiting for {label}; the thinking effort is unchanged."),
    );
    true
}

/// `/permissions`: open the picker. `/permissions <mode>|cycle` switches the
/// current session only, applied by the agent at once (mid-turn included)
/// and never written to the config. `--save` also makes the mode the
/// configured default; `/permissions --save` alone saves the current one.
pub(crate) async fn permissions(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        app.panel = ActivePanel::Permissions(panels::PermissionsPanel::new(
            app.permission_mode().as_str(),
        ));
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
        command_output(
            app,
            "permissions",
            Some(arg),
            CommandResultTone::Error,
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
/// configured default. Shared by `/permissions` and the picker, so both read
/// the same in the transcript.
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
            command_output(
                app,
                "permissions",
                Some(mode.as_str()),
                CommandResultTone::Warning,
                format!("Still waiting for {label}; cannot save the permission mode yet."),
            );
            return;
        }
    }
    if !app.request_permission_mode(op_tx, mode).await {
        command_output(
            app,
            "permissions",
            Some(mode.as_str()),
            CommandResultTone::Error,
            "The agent is not running; the permission mode is unchanged.".to_string(),
        );
        return;
    }
    let message = if save {
        app.save_permission_mode(op_tx, mode).await;
        format!("Permission mode: {} (saved as the default)", mode.as_str())
    } else {
        format!("Permission mode: {} for this session", mode.as_str())
    };
    command_output(
        app,
        "permissions",
        Some(mode.as_str()),
        CommandResultTone::Success,
        message,
    );
}
