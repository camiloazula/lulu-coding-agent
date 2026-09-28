//! Slash commands and the command palette.
//!
//! The command catalog, neutral feedback rendering, and dispatch are kept in
//! separate modules so command metadata remains authoritative without making
//! the dispatcher the dependency hub for unrelated UI messages.

mod catalog;
mod dispatch;
mod feedback;

pub(crate) mod compact;
pub(crate) mod context;
pub(crate) mod info;
pub(crate) mod model;
pub(crate) mod permissions;
pub(crate) mod profile;
pub(crate) mod session;
pub(crate) mod status;

#[cfg(test)]
pub(crate) use catalog::COMMANDS;
pub(crate) use catalog::{
    cmd_matches, is_builtin_verb, is_known_verb, palette, requires_idle, BuiltinHandler, Cmd,
};
pub(crate) use dispatch::{handle_slash, SlashAction};
pub(crate) use feedback::{command_output, error_msg, sys_msg};

pub(super) use dispatch::command_parts;

#[cfg(test)]
mod tests;
