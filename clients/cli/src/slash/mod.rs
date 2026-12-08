//! Slash commands and the command palette.
//!
//! The command catalog, neutral feedback rendering, and dispatch are kept in
//! separate modules so command metadata remains authoritative without making
//! the dispatcher the dependency hub for unrelated UI messages.

mod catalog;
mod dispatch;
mod feedback;

pub(crate) mod aside;
pub(crate) mod compact;
pub(crate) mod context;
pub(crate) mod info;
pub(crate) mod permissions;
pub(crate) mod plugins;
pub(crate) mod profile;
pub(crate) mod project;
pub(crate) mod sandbox;
pub(crate) mod session;
pub(crate) mod skills;
pub(crate) mod status;

#[cfg(test)]
pub(crate) use catalog::COMMANDS;
pub(crate) use catalog::{
    cmd_focus, cmd_matches, command_query, is_builtin_verb, is_known_verb, palette, requires_idle,
    Cmd,
};
pub(crate) use dispatch::{handle_slash, SlashAction};
pub(crate) use feedback::{error_msg, outcome, sys_msg};

pub(super) use agent::commands::command_parts;

#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod tests;
