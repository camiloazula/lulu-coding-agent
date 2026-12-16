//! The management tools: what each answers (one file a tool), and what they
//! share: the texts they answer with, their argument and result types, and
//! how a name given resolves.

mod args;
pub(crate) mod call_tool;
pub(crate) mod get_prompt;
pub(crate) mod list_prompts;
pub(crate) mod list_resources;
pub(crate) mod list_servers;
pub(crate) mod list_tools;
pub(crate) mod read_resource;
mod resolve;
mod texts;

pub(crate) use args::{
    CallToolArgs, EmptyArgs, GetPromptArgs, ListServerItemsArgs, ListToolsArgs, McpCallResult,
    NamedTool, PromptRender, PromptsByServer, ReadResourceArgs, ResourceRead, ResourcesByServer,
    ServerList, ServerSummary, ToolsByServer,
};
pub(crate) use resolve::{reserved_in, Resolved};
pub(crate) use texts::{
    clean_name_wanted, clip, is_error_reply, refusal, rejection, reserved_tool, unknown_server,
    unknown_tool, SUMMARY_NAME_BYTES,
};
