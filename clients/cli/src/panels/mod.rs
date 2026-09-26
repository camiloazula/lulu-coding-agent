//! Interactive overlay panels.
//!
//! When a slash command opens a panel (e.g. /capabilities), the panel takes
//! over the active content area. Status bar stays. Input bar is hidden — the
//! panel owns the keyboard until the user presses Esc.
//!
//! Each panel renders a list/edit body and a hint bar. Panels mutate the shared
//! runtime/global config Arcs in place and enqueue global-doc writes so changes
//! survive across runs without persisting project overlays.

pub(crate) use crate::theme::{ADD_COLOR, DIM_COLOR, ERROR_COLOR, PRIMARY, SECONDARY, THIRD};

mod action;
pub(crate) mod browser;
pub(crate) mod capabilities;
pub(crate) mod capability_settings;
mod chrome;
pub(crate) mod command_result;
pub(crate) mod context;
mod edit;
pub(crate) mod help;
mod layout;
pub(crate) mod logger;
pub(crate) mod mcp;
pub(crate) mod model;
pub(crate) mod model_settings;
mod navigation;
pub(crate) mod permissions;
pub(crate) mod profile;
#[cfg(test)]
mod render_tests;
pub(crate) mod session;
pub(crate) mod skills;
pub(crate) mod telemetry;
pub(crate) mod thinking;

pub(crate) use browser::BrowserPanel;
pub(crate) use capabilities::CapabilitiesPanel;
pub(crate) use capability_settings::CapabilitySettingsPanel;
pub(crate) use command_result::{CommandResultPanel, CommandResultTone};
pub(crate) use context::ContextPanel;
pub(crate) use help::{HelpCommand, HelpPanel};
pub(crate) use logger::LoggerPanel;
pub(crate) use mcp::McpPanel;
pub(crate) use model::ModelPanel;
pub(crate) use model_settings::ModelSettingsPanel;
pub(crate) use permissions::PermissionsPanel;
pub(crate) use profile::ProfilePanel;
pub(crate) use session::SessionPanel;
pub(crate) use skills::SkillsPanel;
pub(crate) use telemetry::TelemetryPanel;
pub(crate) use thinking::ThinkingPanel;

pub(crate) use action::PanelAction;
use chrome::PanelChrome;
pub(crate) use edit::{
    apply_config_change, apply_config_change_with, bool_display, edit_field_line,
    handle_text_edit_input, pad, paste_into_buffer, set_cursor_at_field_end, text_value,
};
#[cfg(test)]
use edit::{edit_field_view, EDIT_PREFIX_W};
#[cfg(test)]
use layout::{hint_line, PANEL_CONTENT_GUTTER};
pub(crate) use layout::{
    inset_panel_content, prefix_span, render_hints, render_panel_lines, render_table_list,
    scroll_offset, split_panel,
};
pub(crate) use layout::{SELECTION_GUTTER, SELECTION_MARK};
pub(crate) use navigation::{handle_arrow_navigation, handle_arrow_navigation_skip};

mod active;
pub(crate) use active::ActivePanel;

#[cfg(test)]
mod tests;
