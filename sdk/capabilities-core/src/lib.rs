//! The capability contract, shared by `agent` and every `capability-*` crate:
//! the `Capability` trait, its hook traits and `Hooks`, the resources one
//! capability offers the others, the context a hook is handed, the registry,
//! and what needs that context (the plugin wire, the sandbox settings, session
//! allow-rules, the guards' paths, the working set and the shell). It
//! re-exports the seven crates it is built on (`shell-syntax`, `tool-types`,
//! `session-state`, `workspace-files`, `shell-jobs`, `context-store`,
//! `integrations`) under the names it has always exported, so a caller names
//! all of it here.

mod capability;
mod code_intelligence;
mod context;
mod defaults;
pub mod guard_paths;
pub mod held;
mod hooks;
mod instruction;
mod permission_facts;
pub mod plugin_wire;
mod registry;
mod resources;
pub mod sandbox;
mod session_rule;
mod setting;
mod shell;
mod slash;
mod status;
mod turn_frozen;
mod working_set;

pub use capability::{
    check_tool_display, check_tool_metadata, register_folder_programs, stop_programs_in,
    Capability, CapabilityGroup, CapabilityKind, FolderPrograms, ToolMetadataError,
};
pub use code_intelligence::{
    AstSearchRequest, CodeIntelligence, DetectLanguagesRequest, RepoMapRequest,
    AST_SEARCH_DEFAULT_LIMIT, AST_SEARCH_MAX_LIMIT, CODE_LANGUAGES,
};
pub use context::{
    AsyncCleanupTracker, CallScope, CapabilityContext, ModelScope, RunScope, SessionScope,
};
pub use context_store::{
    budget, history, memory, quote_around, spill, tidy_title, CompactionEstimate,
    HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, MemoryError, Quote, SessionLayout, SessionMemory, SessionMeta,
    SummaryCall, TraceEntry, TraceFile, TraceLine, TranscriptHit, SEARCH_SCOPE, TITLE_MAX_CHARS,
    TRACE_VERSION,
};
pub use defaults::materialize_defaults;
#[cfg(feature = "test-support")]
pub use guard_paths::link_folder;
pub use guard_paths::native_separators;
pub use held::{GuideFiles, Held};
pub use hooks::{
    DeferredApproval, DeniedApproval, FinishHooks, HookStatus, HookStatusGuard, Hooks, Lifecycle,
    OutputVerdict, RequestEdit, RequestHooks, SessionEndReason, SessionSource, ToolGate, ToolGates,
    ToolResultHooks, TurnAbort, TurnHooks, SHOW_AFTER, TAIL_CONTEXT_CLOSE, TAIL_CONTEXT_OPEN,
};
pub use instruction::{Instruction, Position, WorkflowStep};
pub use integrations::{
    advertise_result_range, allow_words, check_results, decide_claims, export_words,
    from_env_words, is_plain_name, is_plugin_server, mcp_user_server_usable, not_allowed_words,
    owner_of, read_mcp_user_server, skill_md, switch_off_claims, use_words, CanonicalTool,
    ClaimState, Claimant, EgressHow, EgressProxy, EgressProxyHost, EnvSource, EnvStanding,
    KeysOnly, McpServerStatus, McpUserServer, McpUserServerError, PluginMcpServer,
    PluginMcpServers, PluginMcpTransport, PluginSkillRoot, PluginSkillRoots, ReadCallError,
    ResultRange, ResultsLimitError, SandboxedSpawn, SecretDeclaration, SecretEnv, SecretFromStore,
    SecretSpecError, ServerEnv, ServerSecrets, SpawnError, SpawnGuard, SpawnSandbox, ToolAlias,
    ToolAliasDeclaration, ToolAliasError, ToolClaim, ToolClaims, ToolContract, WebSearchArgs,
    WithheldReason, WithheldTool, CONFIG_SECRET_ENV, DEFAULT_MCP_STARTUP_TIMEOUT_SECS,
    DEFAULT_MCP_TOOL_TIMEOUT_SECS, MAX_ALIAS_NAME, MAX_RESULTS_ARG, MAX_SECRET_LABEL, WEB_SEARCH,
    WEB_SEARCH_RESULTS,
};
pub use permission_facts::{
    GuardFact, ModeFact, Outcome, PermissionFacts, ProtectedAct, ProtectedFact,
};
pub use registry::{
    capability_statuses, capability_statuses_from, discover_external, discover_external_cached,
    instantiate_all, register_capability, CapabilityStatus, Registry,
};
pub use resources::{CapabilityResources, Provided, Resource, WorkspaceDirs};
pub use session_rule::{SessionRule, OUTSIDE_WRITE_REASON, READ_OUTSIDE_RULE, WRITE_OUTSIDE_RULE};
pub use session_state::{
    profile_setting, LiveSetting, RecoverPoisonedLock, SessionState, PROFILE_SETTING,
};
pub use setting::{
    CapabilitySetting, CapabilitySettingDefault, CapabilitySettingKind, SettingInputError,
};
pub use shell::{shell_cwd, shell_cwd_now, Shell};
pub use shell_jobs::shell_program::{shell_program, ShellFlavor, ShellProgramError};
#[cfg(feature = "test-support")]
pub use shell_jobs::witness;
pub use shell_jobs::{jobs, process, program_path};
pub use shell_syntax::{
    classify_shell_line, first_shell_command, head_cuts, is_shell_inspection_command,
    runs_inspection_program, shell_hint_kind, shell_line_redirects_to_file, shell_line_words,
    shell_line_writes_file, shell_read, sole_plain_command, strip_leading_cd, HeadCut,
    ShellHintKind, ShellLine, ShellLineKind, ShellScope, SHELL_FILTER_COMMANDS,
    SHELL_INSPECTION_COMMANDS,
};
pub use slash::{CommandScope, SlashCmd, SlashCommandSpec, SlashCommands, SlashOutcome};
pub use status::StatusRow;
pub use tool_types::{
    check_golden, defang, error_envelope, error_essentials, fetches_url, is_error_result,
    is_hostile, is_listing, is_unchanged_result, job_label, lulu_notice, mark_external_content,
    mark_hostile, mcp_addresses, mcp_commands, mcp_paths, mcp_server_name, mcp_texts, model_body,
    model_schema, render_golden, result_summary_line, sanitize_text, sealed, server_name_problem,
    spill_body, split_job_label, strip_hidden, tool_label, tool_name_part, unchanged_summary,
    with_note, CodeFence, GoldenError, ProgressChunk, RawEnvelope, ServerNameProblem, ToolArgs,
    ToolCode, ToolIdentity, ToolProgress, ToolResponse, ToolResult, CONTENT_ARG,
    EXTERNAL_CONTENT_NOTICE, LISTING_WORD, MAX_ERROR_BYTES, MAX_NEXT_BYTES, MAX_SERVER_NAME,
    MAX_SUMMARY_BYTES, MAX_TOOL_NAME_LEN, MAX_TOOL_NAME_PART, MCP_ADDRESS_KEYS,
    MCP_ADDRESS_SCHEMES, MCP_CALL_TOOL, MCP_COMMAND_KEYS, MCP_GET_PROMPT, MCP_PATH_KEYS,
    MCP_TOOL_PREFIX, NOTICE_TAG, PATH_ARG, REPLACEMENT_ARG, TURN_MARKER_TAGS, URL_ARG,
};
pub use turn_frozen::TurnFrozen;
pub use working_set::{
    ChangeEvent, ChangeKind, ChangedFile, FileSides, Outside, RevertPlan, WorkingSet,
    WorkingSetError, REVERT_CALL,
};
pub use workspace_files::{attach, workspace_fs};

#[cfg(test)]
mod tests;
