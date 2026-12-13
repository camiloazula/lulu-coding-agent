//! The arguments of `detect_languages`.

use serde::Deserialize;
use tool_macro::ToolArgs;

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct DetectLanguagesArgs {
    #[field(
        description = "Directory to scan, relative to the workspace root. Defaults to the workspace root."
    )]
    pub(crate) path: Option<String>,
}
