//! Interactive overlay panels, every one a [`sheet::Sheet`] (design spec
//! §9.12).
//!
//! When a slash command opens a panel (e.g. /capabilities), its sheet takes
//! the keyboard below the input until the user presses Esc; the status line
//! stays. A panel builds its sheet's rows and answers the events its keys
//! produce ([`sheet::SheetOwner`]); the sheet draws, scrolls, filters and
//! edits. Panels mutate the shared runtime/global config Arcs in place and
//! enqueue global-doc writes so changes survive across runs without
//! persisting project overlays.

mod action;
pub(crate) mod browser;
pub(crate) mod capabilities;
pub(crate) mod command_result;
pub(crate) mod context;
mod edit;
pub(crate) mod keys;
mod layout;
pub(crate) mod mcp;
pub(crate) mod model;
#[cfg(test)]
mod render_tests;
pub(crate) mod session;
pub(crate) mod settings;
pub(crate) mod sheet;
pub(crate) mod skills;
pub(crate) mod status;
pub(crate) mod telemetry;

pub(crate) use browser::BrowserSheet;
pub(crate) use capabilities::CapabilitiesSheet;
pub(crate) use command_result::CommandResultTone;
pub(crate) use context::ContextSheet;
pub(crate) use keys::KeysSheet;
pub(crate) use mcp::McpSheet;
pub(crate) use model::ModelSheet;
pub(crate) use session::SessionsSheet;
pub(crate) use settings::{EffortSheet, LogsSheet, PermissionsSheet, ProfileSheet};
pub(crate) use skills::SkillsSheet;
pub(crate) use status::StatusSheet;
pub(crate) use telemetry::TelemetrySheet;

pub(crate) use action::PanelAction;
pub(crate) use edit::{apply_config_change, apply_config_change_with, pad, paste_into_buffer};
pub(crate) use layout::{scroll_offset, SELECTION_GUTTER, SELECTION_MARK};

mod active;
pub(crate) use active::ActivePanel;

#[cfg(test)]
mod tests;
