//! The arguments of `repo_map`.

use serde::Deserialize;
use tool_macro::ToolArgs;

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct RepoMapArgs {
    #[field(
        description = "Directory to scan, relative to the workspace root, or absolute for a project's other folder. Defaults to the workspace root."
    )]
    pub(crate) path: Option<String>,
    #[field(
        description = "Languages to map, such as `[\"rust\", \"typescript\"]`. Omit for all the usual code languages."
    )]
    #[serde(default)]
    pub(crate) languages: Vec<String>,
    #[field(
        description = "Most symbols one language pattern may add (default 200). Raise it when the result says symbols are missing."
    )]
    pub(crate) limit_per_pattern: Option<usize>,
}
