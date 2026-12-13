//! The arguments of `ast_search`.

use capabilities_core::{AST_SEARCH_MAX_LIMIT, CODE_LANGUAGES};
use serde::Deserialize;
use tool_macro::ToolArgs;

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct AstSearchArgs {
    #[field(
        description = "The ast-grep pattern, written as code of `language`. `$NAME` matches one node, `$$$` any number."
    )]
    pub(crate) pattern: String,
    #[field(
        description = "The language of the code to search.",
        values = CODE_LANGUAGES
    )]
    pub(crate) language: String,
    #[field(
        description = "Directory to search, relative to the workspace root, or absolute for a project's other folder. Defaults to all folders."
    )]
    pub(crate) path: Option<String>,
    #[field(
        description = "Most hits to return (default 50).",
        min = 1,
        max = AST_SEARCH_MAX_LIMIT
    )]
    pub(crate) limit: Option<usize>,
}
