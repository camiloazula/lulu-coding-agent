//! What a tool is and how it speaks, below `capabilities-core`: the built-in
//! tools' identities and labels (`ToolIdentity`), the response envelope
//! (`ToolResponse`), the traits `#[tool]` checks its types against (`ToolArgs`,
//! `ToolResult`, `sealed`), a tool's progress, the golden schema snapshots, and
//! the text helpers around what the model reads (plain text, code fences, turn
//! markers, external content, a listing's summary). `capabilities-core`
//! re-exports all of it: a caller names it there, and the macros'
//! `capabilities_core::` paths hold.

use shell_syntax::{classify_shell_line, ShellScope};

mod code_fence;
mod external_content;
mod plain_text;
mod read_summary;
mod tool_golden;
mod tool_identity;
mod tool_metadata;
mod tool_progress;
mod tool_response;
mod turn_markers;

pub use code_fence::CodeFence;
pub use external_content::{mark_external_content, EXTERNAL_CONTENT_NOTICE};
pub use plain_text::{is_hostile, mark_hostile, sanitize_text, strip_hidden};
pub use read_summary::{is_listing, LISTING_WORD};
pub use tool_golden::{check as check_golden, model_schema, render as render_golden, GoldenError};
pub use tool_identity::{
    fetches_url, job_label, mcp_addresses, mcp_commands, mcp_paths, mcp_server_name, mcp_texts,
    server_name_problem, split_job_label, tool_label, tool_name_part, ServerNameProblem,
    ToolIdentity, CONTENT_ARG, MAX_SERVER_NAME, MAX_TOOL_NAME_LEN, MAX_TOOL_NAME_PART,
    MCP_ADDRESS_KEYS, MCP_ADDRESS_SCHEMES, MCP_CALL_TOOL, MCP_COMMAND_KEYS, MCP_GET_PROMPT,
    MCP_PATH_KEYS, MCP_TOOL_PREFIX, PATH_ARG, REPLACEMENT_ARG, URL_ARG,
};
pub use tool_metadata::{sealed, RawEnvelope, ToolArgs, ToolResult};
pub use tool_progress::{ProgressChunk, ToolProgress};
pub use tool_response::{
    error_envelope, error_essentials, is_error_result, is_unchanged_result, model_body,
    result_summary_line, spill_body, unchanged_summary, with_note, ToolCode, ToolResponse,
    MAX_ERROR_BYTES, MAX_NEXT_BYTES, MAX_SUMMARY_BYTES,
};
pub use turn_markers::{defang, lulu_notice, NOTICE_TAG, TURN_MARKER_TAGS};
