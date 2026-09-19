//! `/permissions` and `/thinking` slash commands.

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
    // Thinking is a capability: applied live (no engine round-trip / rebuild) by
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

pub(crate) fn permissions(app: &mut App, arg: &str) {
    if arg.is_empty() {
        app.panel = ActivePanel::Permissions(panels::PermissionsPanel::new(
            app.permission_mode().as_str(),
        ));
        return;
    }
    if let Some(label) = app.config_change_blocker() {
        command_output(
            app,
            "permissions",
            Some(arg),
            CommandResultTone::Warning,
            format!("Still waiting for {label}; cannot change permissions yet."),
        );
        return;
    }
    if arg.eq_ignore_ascii_case("cycle") {
        app.cycle_permission_mode();
    } else if let Some(mode) = capability_permission::Mode::parse(arg) {
        app.apply_permission_mode(mode.as_str());
    } else {
        let names = capability_permission::Mode::ALL
            .iter()
            .map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        command_output(
            app,
            "permissions",
            Some(arg),
            CommandResultTone::Error,
            format!("Unknown permission mode: {arg}. Use one of: {names}, cycle"),
        );
        return;
    }
    command_output(
        app,
        "permissions",
        Some(app.permission_mode().as_str()),
        CommandResultTone::Success,
        format!("Permission mode: {}", app.permission_mode().as_str()),
    );
}
