//! Local I/O capability — the OS-backed default backend. It is the local
//! implementation of the `Slot("io")` tool surface: `read`/`write`/`edit`/`bash`
//! (filesystem + shell) plus `text_search` (ripgrep content search), operating
//! on the *local* checkout via the bundled `engine`.
//!
//! Single concept: [`LocalIo`]. It implements
//! [`capabilities_core::Capability`] with `kind = Slot("io")`, so it sits in the
//! slot the user picks via `/capabilities`. A future `capability-io-docker`
//! would be a sibling crate with the same `Slot("io")` — only one of them is
//! loaded per session, which is what guarantees the local file/shell tools here
//! are never exposed when a non-local backend is active.
//!
//! The bundled `engine` (ast-grep + ripgrep over the gitignore-aware walker)
//! also backs the structural code-intelligence tools — `repo_map`/`ast_search` —
//! but those are *advertised* by the sibling `capability-code` crate, which
//! depends on this one and calls [`run_repo_map`]/[`run_ast_search`]. The engine
//! lives here (the backend) so a non-local backend would supply its own.
//!
//! Internally the capability owns its workspace roots behind an `Arc<Inner>`
//! (see the `state` module), while per-session bash cwd tracking lives in the
//! engine-owned capability context state so rebuilding this capability does not
//! reset shell location.

mod engine;
mod format;
mod response;
mod state;
mod tools;

// Public library surface for the sibling `capability-code` crate: the
// code-intelligence implementations (built on this crate's `engine`) plus their
// typed payloads. `capability-code` advertises the tools; the impl lives here
// with the engine.
pub use tools::ast_search::{run_ast_search, AstSearchData};
pub use tools::detect_languages::{
    run_detect_languages, EcosystemMarker, LanguageStat, LanguagesData,
};
pub use tools::repo_map::{run_repo_map, RepoMapData};

/// One-line repo language/ecosystem summary for the workspace root — the
/// project-identity line `session-context` injects each session so the agent
/// grounds "what is this project" in its code, not incidental tooling config.
/// `None` if detection errored. Cheap (a gitignore-aware extension scan).
#[must_use]
pub fn project_language_summary() -> Option<String> {
    run_detect_languages(None).data.map(|d| d.summary_line())
}

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind};
use model::Tool;
use schemars::JsonSchema;
use serde::Deserialize;
use tool_macro::tool;

use crate::response::{BashData, EditData, ReadData, ToolResponse, WriteData};
use crate::tools::text_search::TextSearchData;
use state::Inner;

/// The local OS-backed sandbox capability. Wraps an `Arc<Inner>` so the
/// tool closures the agent invokes can share state cheaply.
#[derive(Clone)]
pub struct LocalIo {
    inner: Arc<Inner>,
}

impl LocalIo {
    /// Build a sandbox rooted at the process's current working
    /// directory. The workspace roots are surfaced via
    /// [`Capability::workspace_dirs`]; `build_agent` installs them into
    /// the shared store after discovery — construction has no side
    /// effects.
    pub fn new() -> Self {
        let pwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::with_workspace(vec![pwd])
    }

    /// Build a sandbox with one or more explicit workspace roots.
    ///
    /// # Panics
    /// Panics if `workspace` is empty.
    pub fn with_workspace(workspace: Vec<PathBuf>) -> Self {
        assert!(
            !workspace.is_empty(),
            "workspace must have at least one root"
        );
        Self {
            inner: Arc::new(Inner { workspace }),
        }
    }
}

impl Default for LocalIo {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Capability for LocalIo {
    fn name(&self) -> &'static str {
        "io-local"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("io")
    }

    fn description(&self) -> &'static str {
        "Local files and shell."
    }

    fn locked(&self) -> bool {
        true
    }

    fn workspace_dirs(&self) -> Option<Vec<PathBuf>> {
        Some(self.inner.workspace.clone())
    }

    fn instructions(&self) -> Option<String> {
        Some(include_str!("prompts/IO.md").to_string())
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![
            self.read_tool(),
            self.write_tool(),
            self.edit_tool(),
            self.bash_tool(),
            // text_search (ripgrep content search) is stateless (resolves via
            // workspace_dirs) and read_only, so it runs without confirmation.
            self.text_search_tool(),
        ]
    }
}

// ── Tool argument types ─────────────────────────────────────────────────────
// One struct per tool: the doc-comment on each field becomes its JSON-schema
// description (via `schemars`), and the struct itself is what the model's JSON
// arguments deserialize into. The `#[tool]` methods below consume them.

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ReadArgs {
    /// File path. Absolute or relative to the workspace root.
    path: String,
    /// 1-indexed first line to read (inclusive). Defaults to 1.
    start_line: Option<i64>,
    /// 1-indexed last line to read (inclusive). Defaults to end of file.
    end_line: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct WriteArgs {
    /// Destination file path. Absolute or relative to the workspace root.
    path: String,
    /// Full new file content.
    content: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct EditArgs {
    /// File to edit. Absolute or relative to the workspace root.
    path: String,
    /// String to find. Must appear exactly once.
    old_str: String,
    /// Replacement string.
    new_str: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct BashArgs {
    /// Shell command line. Run with the user's $SHELL or /bin/sh.
    command: String,
    /// Seconds before the command (and its process group) is killed with SIGKILL. Defaults to 30.
    timeout: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct TextSearchArgs {
    /// Text to find. A literal substring by default; a regular expression when `regex` is true.
    pattern: String,
    /// Treat `pattern` as a regular expression (default false).
    #[serde(default)]
    regex: bool,
    /// Case-insensitive matching (default false).
    #[serde(default)]
    case_insensitive: bool,
    /// Match only on word boundaries, so `id` won't match inside `width` (default false).
    #[serde(default)]
    whole_word: bool,
    /// Lines of surrounding context to include before and after each match, like ripgrep -C (default 0).
    context: Option<usize>,
    /// Restrict the search to files matching these gitignore-style globs, e.g. `["*.rs", "src/**"]`. Empty = all files.
    #[serde(default)]
    glob: Vec<String>,
    /// Skip files matching these gitignore-style globs, e.g. `["*.test.ts", "vendor/**"]`.
    #[serde(default)]
    exclude: Vec<String>,
    /// Directory or file to search, relative to the workspace root. Defaults to the workspace root.
    path: Option<String>,
    /// Max hits to return (default 200).
    limit: Option<usize>,
}

// ── Tools ───────────────────────────────────────────────────────────────────
// Each method is the tool's handler; `#[tool]` generates a matching
// `<name>_tool()` builder (called from `tools()` above). `read` and the
// code-intel tools are `read_only`; `write`/`edit`/`bash` mutate and so are
// confirmed at the approval gate. The per-tool `#[tracing::instrument]` keeps
// each tool's span (name + key field) exactly as before.

impl LocalIo {
    #[tool(
        name = "read",
        description = "Read file contents. For directories lists entries. Large files are automatically truncated.",
        read_only
    )]
    #[tracing::instrument(name = "tool.read", skip_all, fields(tool.path = %args.path))]
    async fn read(&self, args: ReadArgs) -> Result<ToolResponse<ReadData>, String> {
        Ok(tools::read::run_read(&self.inner, args.path, args.start_line, args.end_line).await)
    }

    #[tool(
        name = "write",
        description = "Write content to a file. Creates parent directories if needed."
    )]
    #[tracing::instrument(name = "tool.write", skip_all, fields(tool.path = %args.path))]
    async fn write(&self, args: WriteArgs) -> Result<ToolResponse<WriteData>, String> {
        Ok(tools::write::run_write(&self.inner, args.path, args.content).await)
    }

    #[tool(
        name = "edit",
        description = "Replace a unique string in a file. old_str must appear exactly once."
    )]
    #[tracing::instrument(name = "tool.edit", skip_all, fields(tool.path = %args.path))]
    async fn edit(&self, args: EditArgs) -> Result<ToolResponse<EditData>, String> {
        Ok(tools::edit::run_edit(&self.inner, args.path, args.old_str, args.new_str).await)
    }

    #[tool(
        name = "bash",
        description = "Execute a shell command. Returns exit code, stdout tail, and key error lines."
    )]
    #[tracing::instrument(name = "tool.bash", skip_all, fields(tool.command = %format::truncate_chars(&args.command, 200)))]
    async fn bash(
        &self,
        ctx: CapabilityContext,
        args: BashArgs,
    ) -> Result<ToolResponse<BashData>, String> {
        Ok(tools::bash::run_bash(&self.inner, &ctx, args.command, args.timeout).await)
    }

    #[tool(
        name = "text_search",
        description = "Search file CONTENTS across the workspace for a string or regex, respecting .gitignore. Powered by ripgrep's engine. Returns file:line:text for every matching line (with optional surrounding context). Use this to count or locate references to a symbol — it is the reliable way to answer 'is X used / where is X called', unlike ast_search which matches code structure for a single language. This is NOT a shell: to LIST a directory's files, call `read` with a directory path; pass only the search term as `pattern`, never a shell command like `ls -R` or `find .`.",
        read_only
    )]
    #[tracing::instrument(name = "tool.text_search", skip_all, fields(tool.pattern = %args.pattern))]
    async fn text_search(
        &self,
        args: TextSearchArgs,
    ) -> Result<ToolResponse<TextSearchData>, String> {
        // ripgrep's engine walks + reads files synchronously (blocking std::fs).
        // Off-load it to the blocking pool so a big-workspace search can't stall
        // an async worker; keep the tool span attached across the thread hop.
        let span = tracing::Span::current();
        tokio::task::spawn_blocking(move || {
            let _g = span.entered();
            tools::text_search::run_text_search(tools::text_search::TextSearchArgsRef {
                pattern: &args.pattern,
                regex: args.regex,
                case_insensitive: args.case_insensitive,
                whole_word: args.whole_word,
                context: args.context,
                include_globs: args.glob,
                exclude_globs: args.exclude,
                path_arg: args.path.as_deref(),
                limit: args.limit,
            })
        })
        .await
        .map_err(|e| format!("text_search worker failed: {e}"))
    }
}

#[cfg(test)]
mod cap_metadata_tests {
    use super::*;
    use capabilities_core::Capability;

    /// Every sandbox tool (and every one of its parameters) must carry a
    /// non-empty description — a tool whose `#[tool(...)]` omits `description`,
    /// or a parameter field added without a doc-comment, fails here.
    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&LocalIo::new().tools()).unwrap();
    }
}
