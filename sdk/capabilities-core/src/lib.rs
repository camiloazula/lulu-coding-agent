//! Core capability abstractions shared across `agent` and every
//! `capability-*` crate.

pub mod attach;
pub mod budget;
mod capability;
mod code_intelligence;
mod context;
mod defaults;
pub mod history;
mod history_maintenance;
mod hooks;
mod live_setting;
pub mod memory;
pub mod process;
mod profile;
mod registry;
mod session_state;
mod slash;
pub mod spill;
mod status;
mod tool_identity;
mod tool_response;
pub mod workspace_fs;

pub use capability::{
    check_tool_metadata, Capability, CapabilityKind, CapabilitySetting, CapabilitySettingDefault,
    CapabilitySettingKind,
};
pub use code_intelligence::{
    AstSearchRequest, CapabilityResources, CodeIntelligence, DetectLanguagesRequest, RepoMapRequest,
};
pub use context::{AsyncCleanupTracker, CapabilityContext};
pub use defaults::{materialize_defaults, materialize_defaults_with_registry};
pub use history_maintenance::{
    HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger,
};
pub use hooks::{
    DeferredApproval, DeniedApproval, OutputVerdict, RequestEdit, ToolGate, TAIL_CONTEXT_HEADER,
};
pub use live_setting::LiveSetting;
pub use memory::{MemoryError, SessionLayout, SessionMemory, SessionMeta};
pub use profile::{profile_setting, PROFILE_SETTING};
pub use registry::{
    capability_statuses, capability_statuses_from, capability_statuses_with_registry,
    discover_external, discover_external_cached, discover_external_cached_with_registry,
    discover_external_with_registry, instantiate_all, instantiate_all_with_registry,
    register_capability, register_capability_in, CapabilityStatus, Registry,
};
pub use session_state::SessionState;
pub use slash::{SlashCmd, SlashCommandSpec, SlashOutcome};
pub use status::StatusRow;
pub use tool_identity::{
    first_shell_command, is_shell_inspection_command, ToolIdentity, SHELL_INSPECTION_COMMANDS,
};
pub use tool_response::{is_error_result, ToolCode, ToolResponse};

#[cfg(test)]
mod tests;
