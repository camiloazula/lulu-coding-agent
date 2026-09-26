//! `/permissions` and `/thinking` slash commands.

use agent::AgentOp;
use capability_permission::Mode;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::{self, ActivePanel, CommandResultTone};

use super::command_output;

pub(crate) fn thinking(app: &mut App, arg: &str) {
    // Effort is per-provider, and the selection carries its provider, so this is
    // the one check needed: no selection means there is nothing to configure.
    // (It used to also guard against a model id whose provider would not parse —
    // a state `ModelRef` cannot represent.)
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
    let levels: Vec<&'static str> = providers::effort_level_names(provider);

    if arg.is_empty() {
        let current = app.thinking_level();
        app.panel = ActivePanel::Thinking(panels::ThinkingPanel::new(levels, &current));
        return;
    }
    if let Some(label) = app.config_change_blocker() {
        command_output(
            app,
            "thinking",
            Some(arg),
            CommandResultTone::Warning,
            format!("Still waiting for {label}; cannot change thinking yet."),
        );
        return;
    }
    // Thinking is a capability: applied live (no agent round-trip / rebuild) by
    // setting the active provider's level + persisting it; the next request picks
    // it up. Validate against THIS provider's levels so e.g. `max` is rejected on
    // OpenAI rather than silently clamped.
    if levels.iter().any(|l| l.eq_ignore_ascii_case(arg)) {
        // Don't switch effort mid-turn: an in-flight turn re-sends signed
        // `Part::Thinking` blocks every iteration, and dropping thinking under
        // them 400s the request.
        if app.turn.is_streaming {
            command_output(
                app,
                "thinking",
                Some(arg),
                CommandResultTone::Warning,
                "Finish or cancel the current turn before changing thinking.".to_string(),
            );
            return;
        }
        let msg = app.apply_thinking_level(arg);
        command_output(app, "thinking", Some(arg), CommandResultTone::Success, msg);
    } else {
        command_output(
            app,
            "thinking",
            Some(arg),
            CommandResultTone::Error,
            format!(
                "Unknown thinking effort '{arg}' for {}. Use one of: {}",
                provider.as_str(),
                levels.join(", ")
            ),
        );
    }
}

/// The flag that also makes the chosen mode the configured default.
pub(crate) const SAVE_FLAG: &str = "--save";

/// `/permissions`: open the picker. `/permissions <mode>|cycle` switches the
/// current session only, applied by the agent at once (mid-turn included)
/// and never written to the config. `--save` also makes the mode the
/// configured default; `/permissions --save` alone saves the current one.
pub(crate) async fn permissions(app: &mut App, op_tx: &mpsc::Sender<AgentOp>, arg: &str) {
    let save = arg
        .split_whitespace()
        .any(|word| word.eq_ignore_ascii_case(SAVE_FLAG));
    let words: Vec<&str> = arg
        .split_whitespace()
        .filter(|word| !word.eq_ignore_ascii_case(SAVE_FLAG))
        .collect();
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
