//! What the management tools share: the texts they answer with, their
//! argument and result types, and how a name given resolves.

mod resolve;
mod texts;
mod types;

pub(crate) use resolve::{reserved_in, Resolved};
pub(crate) use texts::{
    clean_name_wanted, clip, is_error_reply, refusal, rejection, reserved_tool, unknown_server,
    unknown_tool, SUMMARY_NAME_BYTES,
};
pub(crate) use types::{
    CallToolArgs, EmptyArgs, GetPromptArgs, ListServerItemsArgs, ListToolsArgs, McpCallResult,
    Named, PromptRender, PromptsByServer, ReadResourceArgs, ResourceRead, ResourcesByServer,
    ServerList, ServerSummary, ToolsByServer,
};
