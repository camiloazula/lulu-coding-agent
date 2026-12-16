//! The io tools' argument types, one struct per tool: `#[derive(ToolArgs)]`
//! gives each field its model-facing description through
//! `#[field(description = ...)]`, and the struct itself is what the model's
//! JSON arguments deserialize into. The `#[tool]` methods of `capability.rs`
//! consume them.

use serde::Deserialize;
use tool_macro::ToolArgs;

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ReadArgs {
    #[field(description = "File path. Absolute or relative to the workspace root.")]
    pub(crate) path: String,
    #[field(description = "1-indexed first line to read (inclusive). Defaults to 1.")]
    pub(crate) start_line: Option<i64>,
    #[field(description = "1-indexed last line to read (inclusive). Defaults to end of file.")]
    pub(crate) end_line: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct WriteArgs {
    #[field(description = "Destination file path. Absolute or relative to the workspace root.")]
    pub(crate) path: String,
    #[field(description = "The whole content the file will have.")]
    pub(crate) content: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct EditArgs {
    #[field(description = "File to edit. Absolute or relative to the workspace root.")]
    pub(crate) path: String,
    #[field(
        description = "Text to replace, copied from a `read` result without its `N: ` line-number prefixes. Must occur once in the file."
    )]
    pub(crate) old_str: String,
    #[field(description = "Text that takes its place.")]
    pub(crate) new_str: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct BashArgs {
    #[field(
        description = "Shell command line, run with bash from the workspace root (/bin/bash, else $SHELL, else /bin/sh; bash 3.2 on macOS: no mapfile or declare -A). A `cd` persists to later calls, not out of the workspace."
    )]
    pub(crate) command: String,
    #[field(
        description = "True starts the command in the background and returns after 2 s, or as \
                       soon as it ends: for test suites, builds and servers. Then `wait`. One \
                       background job at a time."
    )]
    pub(crate) background: Option<bool>,
}

/// `wait` and `stop` take nothing: they act on the session's one job.
#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct NoArgs {}

/// The model-facing arguments are the few a small model fills in reliably:
/// the pattern, where to look, case, and regex. Whole-word matching, context
/// lines, globs and the hit limit stay in the search engine
/// ([`super::text_search::TextSearchArgsRef`]) at their defaults; a model that
/// still sends one of them is ignored, not rejected.
#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct TextSearchArgs {
    #[field(
        description = "Text to find. A literal substring by default; a regular expression when `regex` is true."
    )]
    pub(crate) pattern: String,
    #[field(description = "Treat `pattern` as a regular expression (default false).")]
    #[serde(default)]
    pub(crate) regex: bool,
    #[field(description = "Case-insensitive matching (default false).")]
    #[serde(default)]
    pub(crate) case_insensitive: bool,
    #[field(
        description = "Directory or file to search, relative to the workspace root, or absolute for a project's other folder. Defaults to all folders."
    )]
    pub(crate) path: Option<String>,
}
