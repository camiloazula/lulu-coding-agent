//! Headless slash-command execution — the non-TUI sibling of the CLI's
//! interactive dispatch. A frontend without a terminal (e.g. the ACP adapter)
//! lists commands via
//! [`Agent::slash_command_list`](super::Agent::slash_command_list) and runs
//! one via [`Agent::run_slash`](super::Agent::run_slash), which returns
//! display TEXT (or an error) instead of driving `App` panels. The CLI's own
//! dispatch is untouched: interactive commands (model picker, capability
//! toggles, …) stay in the TUI; this path only covers what has a meaningful
//! headless form — the agent's built-in verbs plus every capability verb,
//! routed through the bundle.

use std::collections::HashSet;

use capabilities_core::{SlashCmd, SlashCommandSpec};

use crate::commands::Builtin;

/// A headless verb that is a row of the builtin table: its words come from
/// [`Builtin`], so the headless list and every frontend's say the same.
const fn builtin_row(builtin: Builtin) -> SlashCmd {
    SlashCmd {
        name: builtin.name(),
        description: builtin.description(),
        aliases: builtin.aliases(),
        input_hint: builtin.usage(),
        starts_model_turn: false,
    }
}

/// Agent-owned headless verbs. Kept as one table so
/// [`Agent::slash_command_list`](super::Agent::slash_command_list) and
/// [`Agent::run_slash`](super::Agent::run_slash) can't drift.
pub(super) const BUILTINS: &[SlashCmd] = &[
    builtin_row(Builtin::Compact),
    builtin_row(Builtin::Context),
    builtin_row(Builtin::Clear),
    // The headless command list, for a host with no table of its own. The
    // table makes `/help` an alias of `/keys`, which ACP answers itself, so
    // an editor never lists this row.
    SlashCmd {
        name: "help",
        description: "List available commands",
        aliases: &[],
        input_hint: None,
        starts_model_turn: false,
    },
    builtin_row(Builtin::Status),
];

pub(super) fn push_command(
    commands: &mut Vec<SlashCommandSpec>,
    claimed: &mut HashSet<String>,
    mut command: SlashCommandSpec,
) {
    let canonical = command.name.to_ascii_lowercase();
    if command.name.is_empty() || claimed.contains(&canonical) {
        return;
    }
    claimed.insert(canonical);
    command.aliases.retain(|alias| {
        let alias = alias.to_ascii_lowercase();
        !alias.is_empty() && claimed.insert(alias)
    });
    commands.push(command);
}
