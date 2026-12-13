//! Core capability abstractions shared across `agent` and every
//! `capability-*` crate.

// The derives of `tool-macro` name this crate by its path, as every other
// crate writes it: the contract's own argument type derives `ToolArgs` here.
extern crate self as capabilities_core;

pub mod attach;
pub mod budget;
mod canonical_tool;
mod capability;
mod code_fence;
mod code_intelligence;
mod context;
mod defaults;
mod external_content;
pub mod guard_paths;
pub mod held;
pub mod history;
mod history_maintenance;
mod hook_traits;
mod hooks;
mod instruction;
pub mod jobs;
mod lifecycle;
mod live_setting;
mod mcp_server_status;
mod mcp_user_server;
pub mod memory;
mod permission_facts;
mod plain_text;
mod plugin_mcp_servers;
mod plugin_skill_roots;
pub mod plugin_wire;
pub use lifecycle::{Lifecycle, SessionEndReason, SessionSource};
mod hook_status;
mod poisoned_lock;
pub mod process;
mod profile;
mod registry;
mod resources;
pub mod sandbox;
mod secret_env;
mod secret_from_store;
mod session_rule;
mod session_state;
mod setting;
mod shell;
mod shell_cut;
mod shell_kind;
mod shell_line;
pub mod shell_read;
pub mod skill_md;
mod slash;
pub mod spill;
mod status;
mod tool_golden;
mod tool_identity;
mod tool_metadata;
mod tool_progress;
mod tool_response;
mod turn_frozen;
mod turn_markers;
mod working_set;
pub mod workspace_fs;

pub use canonical_tool::{
    advertise_result_range, check_results, decide_claims, is_plain_name, owner_of,
    switch_off_claims, CanonicalTool, ClaimState, Claimant, ResultRange, ToolAlias,
    ToolAliasDeclaration, ToolClaim, ToolClaims, ToolContract, WebSearchArgs, MAX_ALIAS_NAME,
    MAX_RESULTS_ARG, WEB_SEARCH, WEB_SEARCH_RESULTS,
};
pub use capability::{
    check_tool_display, check_tool_metadata, Capability, CapabilityGroup, CapabilityKind,
};
pub use code_fence::CodeFence;
pub use code_intelligence::{
    AstSearchRequest, CodeIntelligence, DetectLanguagesRequest, RepoMapRequest,
    AST_SEARCH_DEFAULT_LIMIT, AST_SEARCH_MAX_LIMIT, CODE_LANGUAGES,
};
pub use context::{
    AsyncCleanupTracker, CallScope, CapabilityContext, ModelScope, RunScope, SessionScope,
};
pub use defaults::materialize_defaults;
pub use external_content::{mark_external_content, EXTERNAL_CONTENT_NOTICE};
pub use held::{GuideFiles, Held};
pub use history_maintenance::{
    CompactionEstimate, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, SummaryCall,
};
pub use hook_status::{HookStatus, HookStatusGuard, SHOW_AFTER};
pub use hook_traits::{
    FinishHooks, Hooks, RequestHooks, ToolGates, ToolResultHooks, TurnAbort, TurnHooks,
};
pub use hooks::{
    DeferredApproval, DeniedApproval, OutputVerdict, RequestEdit, ToolGate, TAIL_CONTEXT_CLOSE,
    TAIL_CONTEXT_OPEN,
};
pub use instruction::{Instruction, Position, WorkflowStep};
pub use live_setting::LiveSetting;
pub use mcp_server_status::McpServerStatus;
pub use mcp_user_server::{
    mcp_user_server_usable, read_mcp_user_server, KeysOnly, McpUserServer,
    DEFAULT_MCP_STARTUP_TIMEOUT_SECS, DEFAULT_MCP_TOOL_TIMEOUT_SECS,
};
pub use memory::{
    quote_around, tidy_title, MemoryError, Quote, SessionLayout, SessionMemory, SessionMeta,
    TraceEntry, TraceFile, TraceLine, TranscriptHit, SEARCH_SCOPE, TITLE_MAX_CHARS, TRACE_VERSION,
};
pub use permission_facts::{
    GuardFact, ModeFact, Outcome, PermissionFacts, ProtectedAct, ProtectedFact,
};
pub use plain_text::{is_hostile, mark_hostile, sanitize_text};
pub use plugin_mcp_servers::{
    EgressHow, EgressProxy, EgressProxyHost, PluginMcpServer, PluginMcpServers, PluginMcpTransport,
    SandboxedSpawn, SpawnGuard, SpawnSandbox, WithheldReason, WithheldTool,
};
pub use plugin_skill_roots::{PluginSkillRoot, PluginSkillRoots};
pub use poisoned_lock::RecoverPoisonedLock;
pub use profile::{profile_setting, PROFILE_SETTING};
pub use registry::{
    capability_statuses, capability_statuses_from, discover_external, discover_external_cached,
    instantiate_all, register_capability, CapabilityStatus, Registry,
};
pub use resources::{CapabilityResources, Provided, Resource, WorkspaceDirs};
pub use secret_env::{
    allow_words, export_words, from_env_words, is_plugin_server, not_allowed_words, use_words,
    EnvSource, SecretEnv, ServerEnv, CONFIG_SECRET_ENV,
};
pub use secret_from_store::{SecretDeclaration, SecretFromStore, ServerSecrets, MAX_SECRET_LABEL};
pub use session_rule::{SessionRule, OUTSIDE_WRITE_REASON, READ_OUTSIDE_RULE, WRITE_OUTSIDE_RULE};
pub use session_state::SessionState;
pub use setting::{
    CapabilitySetting, CapabilitySettingDefault, CapabilitySettingKind, SettingInputError,
};
pub use shell::{shell_cwd, shell_cwd_now, shell_program, Shell, ShellFlavor};
pub use shell_cut::{head_cuts, HeadCut};
pub use shell_kind::{
    classify_shell_line, first_shell_command, is_shell_inspection_command, runs_inspection_program,
    shell_hint_kind, strip_leading_cd, ShellHintKind, ShellLineKind, SHELL_FILTER_COMMANDS,
    SHELL_INSPECTION_COMMANDS,
};
pub use shell_line::{
    shell_line_redirects_to_file, shell_line_words, shell_line_writes_file, sole_plain_command,
    ShellLine, ShellScope,
};
pub use slash::{CommandScope, SlashCmd, SlashCommandSpec, SlashCommands, SlashOutcome};
pub use status::StatusRow;
pub use tool_golden::{check as check_golden, model_schema, render as render_golden};
pub use tool_identity::{
    fetches_url, job_label, mcp_addresses, mcp_commands, mcp_paths, mcp_server_name, mcp_texts,
    server_name_problem, split_job_label, tool_label, tool_name_part, ToolIdentity, CONTENT_ARG,
    MAX_SERVER_NAME, MAX_TOOL_NAME_LEN, MAX_TOOL_NAME_PART, MCP_ADDRESS_KEYS, MCP_ADDRESS_SCHEMES,
    MCP_CALL_TOOL, MCP_COMMAND_KEYS, MCP_GET_PROMPT, MCP_PATH_KEYS, MCP_TOOL_PREFIX, PATH_ARG,
    REPLACEMENT_ARG, URL_ARG,
};
pub use tool_metadata::{sealed, RawEnvelope, ToolArgs, ToolResult};
pub use tool_progress::{ProgressChunk, ToolProgress};
pub use tool_response::{
    error_envelope, error_essentials, is_error_result, is_unchanged_result, model_body,
    result_summary_line, spill_body, unchanged_summary, with_note, ToolCode, ToolResponse,
    MAX_ERROR_BYTES, MAX_NEXT_BYTES, MAX_SUMMARY_BYTES,
};
pub use turn_frozen::TurnFrozen;
pub use turn_markers::{defang, lulu_notice, NOTICE_TAG, TURN_MARKER_TAGS};
pub use working_set::{
    ChangeEvent, ChangeKind, ChangedFile, FileSides, Outside, RevertPlan, WorkingSet,
    WorkingSetError, REVERT_CALL,
};

#[cfg(test)]
mod tests;
