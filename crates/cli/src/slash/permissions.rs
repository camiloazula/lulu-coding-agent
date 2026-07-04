//! `/permissions` and `/thinking` slash commands.

use crate::app::App;
use crate::panels::{self, ActivePanel};

use super::sys_msg;

pub(crate) fn thinking(app: &mut App, arg: &str) {
    // Effort is per-provider, so a model must be active to know which provider's
    // levels apply. Without one, there's nothing to configure.
    if app.model_name.trim().is_empty() {
        sys_msg(
            app,
            "Assign a model first with /model before setting a thinking effort.".to_string(),
        );
        return;
    }
    // The active provider's supported levels (its own set, owned by the provider
    // crate) plus the universal "off" (omit the effort param entirely — distinct
    // from any provider's own "none" value).
    let provider = capability_thinking::provider_of(&app.model_name);
    let levels: Vec<&'static str> = providers::effort_level_names(provider);

    if arg.is_empty() {
        let current = app.thinking_level();
        app.panel = ActivePanel::Thinking(panels::ThinkingPanel::new(levels, &current));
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
        if app.is_streaming {
            sys_msg(
                app,
                "Finish or cancel the current turn before changing thinking.".to_string(),
            );
            return;
        }
        let msg = app.apply_thinking_level(arg);
        sys_msg(app, msg);
    } else {
        sys_msg(
            app,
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
    if arg == "cycle" {
        app.cycle_permission_mode();
    } else if let Some(mode) = capability_permission::Mode::parse(arg) {
        app.apply_permission_mode(mode.as_str());
    } else {
        let names = capability_permission::Mode::ALL
            .iter()
            .map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        sys_msg(
            app,
            format!("Unknown permission mode: {arg}. Use one of: {names}"),
        );
        return;
    }
    sys_msg(
        app,
        format!("Permission mode: {}", app.permission_mode().as_str()),
    );
}
