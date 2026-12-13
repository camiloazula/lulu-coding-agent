//! The io capability: `LocalIo`, its constructors, `impl Capability`, `impl CodeIntelligence`,
//! the tools' argument types and the `#[tool]` methods.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{
    AstSearchRequest, Capability, CapabilityContext, CapabilityKind, CodeIntelligence,
    DetectLanguagesRequest, Instruction, Provided, RepoMapRequest, WorkflowStep, WorkspaceDirs,
};
use model::Tool;
use serde::Deserialize;
use tool_macro::{tool, ToolArgs};

use crate::response::{BashData, EditData, ReadData, ToolResponse, WriteData};
use crate::state::{self, Inner};
use crate::tools::text_search::TextSearchData;
use crate::{
    changes, format, run_ast_search, run_detect_languages, run_repo_map, sandbox, shell, tools,
    working_set, ID,
};

/// The local OS-backed sandbox capability. Wraps an `Arc<Inner>` so the
/// tool closures the agent invokes can share state cheaply.
#[derive(Clone)]
pub struct LocalIo {
    pub(crate) inner: Arc<Inner>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LocalIoBuildError {
    #[error("local I/O requires at least one workspace root")]
    EmptyWorkspace,
}

impl LocalIo {
    /// Build a sandbox rooted at the process's current working
    /// directory. The workspace roots are surfaced via
    /// [`Capability::provide`]; `build_agent` installs them into
    /// the bundle and capability resources after discovery — construction has no side
    /// effects.
    pub fn new() -> Self {
        let pwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            inner: Arc::new(Inner::new(vec![pwd])),
        }
    }

    /// Build a sandbox with one or more explicit workspace roots.
    ///
    pub fn with_workspace(workspace: Vec<PathBuf>) -> Result<Self, LocalIoBuildError> {
        if workspace.is_empty() {
            return Err(LocalIoBuildError::EmptyWorkspace);
        }
        Ok(Self {
            inner: Arc::new(Inner::new(workspace)),
        })
    }
}

impl LocalIo {
    /// The same backend with its commands run outside the OS sandbox, for a
    /// host that isolates them itself (a container, a test binary that is
    /// no launcher). No setting turns the sandbox back on for it; the user's
    /// own switch is the `sandbox` setting.
    #[must_use]
    pub fn without_sandbox(self) -> Self {
        self.inner.set_host_isolated();
        self
    }

    /// The same backend where a command may run `secs` seconds in the
    /// foreground before it carries on as the session's job, and where
    /// `wait` blocks at most that long: the `bash_foreground_secs` setting,
    /// for a host that does not read the configuration (a test).
    #[must_use]
    pub fn with_foreground_secs(self, secs: u64) -> Self {
        self.inner.set_foreground(secs);
        self
    }
}

impl Default for LocalIo {
    fn default() -> Self {
        Self::new()
    }
}

impl Capability for LocalIo {
    fn name(&self) -> &'static str {
        ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("io")
    }

    fn description(&self) -> &'static str {
        "Files and shell"
    }

    fn display_name(&self) -> &'static str {
        "io"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn locked(&self) -> bool {
        true
    }

    /// The variable a provider's `api_key_env` names is a credential too: no
    /// `bash` child inherits it (a rebuild on a config change re-runs this).
    fn settings(&self) -> &'static [capabilities_core::CapabilitySetting] {
        sandbox::SETTINGS
    }

    /// The variable a provider's `api_key_env` names is a credential too, and
    /// the sandbox's settings apply to every session's next command: a safety
    /// boundary is the user's, not one session's (`docs/design/sandbox.md`).
    fn configure(&self, cfg: &config::Config) {
        self.inner.set_secret_env(cfg.secret_env_vars());
        self.inner.set_sandbox(sandbox::Settings::from_config(cfg));
        self.inner
            .set_foreground(capabilities_core::sandbox::foreground_secs(cfg));
        capabilities_core::sandbox::record_kernel(sandbox::support(), sandbox::signals_scoped());
    }

    fn provide(&self, out: &mut Provided) {
        out.provide::<WorkspaceDirs>(self.inner.workspace.clone());
        out.provide::<dyn CodeIntelligence>(Arc::new(self.clone()));
        out.provide::<dyn capabilities_core::WorkingSet>(Arc::new(working_set::IoWorkingSet {
            inner: self.inner.clone(),
        }));
        out.provide::<dyn capabilities_core::Shell>(Arc::new(shell::IoShell {
            inner: self.inner.clone(),
        }));
    }

    fn status_rows(&self, ctx: &CapabilityContext) -> Vec<capabilities_core::StatusRow> {
        let settings = self.inner.sandbox();
        let support = sandbox::support();
        // On, but a command would be refused: say why and the fix, where the
        // person looks, instead of the settings the refusal makes moot.
        let words = match sandbox::refusal_now(&self.inner.workspace, &settings) {
            Some(refusal) => sandbox::Settings::blocked_words(&support, &refusal.to_string()),
            None => settings.status_words(&support, sandbox::signals_scoped()),
        };
        let mut rows = vec![
            working_set::status_row(&self.inner.workspace, ctx),
            capabilities_core::StatusRow::new("sandbox", words),
        ];
        let skipped = settings.skipped_writable();
        if settings.enabled && !skipped.is_empty() {
            rows.push(capabilities_core::StatusRow::new(
                "sandbox skips",
                skipped.join("; "),
            ));
        }
        rows
    }

    fn instructions(&self) -> Vec<Instruction> {
        [
            (WorkflowStep::Inspect, include_str!("prompts/INSPECT.md")),
            (WorkflowStep::Modify, include_str!("prompts/MODIFY.md")),
            (WorkflowStep::Test, include_str!("prompts/TEST.md")),
        ]
        .into_iter()
        .flat_map(|(step, text)| Instruction::lines(step, text))
        .collect()
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![
            self.read_tool(),
            self.write_tool(),
            self.edit_tool(),
            self.bash_tool(),
            self.wait_tool(),
            self.stop_tool(),
            // text_search (ripgrep content search) is stateless (resolves via
            // workspace_dirs) and read_only, so it runs without confirmation.
            self.text_search_tool(),
        ]
    }
}

#[async_trait]
impl CodeIntelligence for LocalIo {
    async fn repo_map(&self, request: RepoMapRequest) -> Result<serde_json::Value, String> {
        let span = tracing::Span::current();
        let workspace = self.inner.workspace.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = span.entered();
            serde_json::to_value(run_repo_map(
                &workspace,
                request.path.as_deref(),
                Some(request.languages),
                request.limit_per_pattern,
            ))
            .map_err(|error| format!("repo_map result encode failed: {error}"))
        })
        .await
        .map_err(|error| format!("repo_map worker failed: {error}"))?
    }

    async fn detect_languages(
        &self,
        request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, String> {
        let span = tracing::Span::current();
        let workspace = self.inner.workspace.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = span.entered();
            serde_json::to_value(run_detect_languages(&workspace, request.path.as_deref()))
                .map_err(|error| format!("detect_languages result encode failed: {error}"))
        })
        .await
        .map_err(|error| format!("detect_languages worker failed: {error}"))?
    }

    async fn ast_search(&self, request: AstSearchRequest) -> Result<serde_json::Value, String> {
        let span = tracing::Span::current();
        let workspace = self.inner.workspace.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = span.entered();
            serde_json::to_value(run_ast_search(
                &workspace,
                &request.pattern,
                &request.language,
                request.path.as_deref(),
                request.limit,
            ))
            .map_err(|error| format!("ast_search result encode failed: {error}"))
        })
        .await
        .map_err(|error| format!("ast_search worker failed: {error}"))?
    }

    fn project_summary(&self) -> Option<String> {
        run_detect_languages(&self.inner.workspace, None)
            .data
            .map(|data| data.summary_line())
    }

    fn primary_language(&self) -> Option<String> {
        run_detect_languages(&self.inner.workspace, None)
            .data
            .and_then(|data| data.languages.into_iter().next())
            .map(|language| format!("{} {}%", language.language.to_lowercase(), language.percent))
    }

    fn languages(&self) -> Vec<String> {
        run_detect_languages(&self.inner.workspace, None)
            .data
            .map(|data| {
                data.languages
                    .into_iter()
                    .map(|language| language.language)
                    .collect()
            })
            .unwrap_or_default()
    }
}

// ── Tool argument types ─────────────────────────────────────────────────────
// One struct per tool: `#[derive(ToolArgs)]` gives each field its model-facing
// description through `#[field(description = ...)]`, and the struct itself is what
// the model's JSON arguments deserialize into. The `#[tool]` methods below consume them.

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct ReadArgs {
    #[field(description = "File path. Absolute or relative to the workspace root.")]
    path: String,
    #[field(description = "1-indexed first line to read (inclusive). Defaults to 1.")]
    start_line: Option<i64>,
    #[field(description = "1-indexed last line to read (inclusive). Defaults to end of file.")]
    end_line: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct WriteArgs {
    #[field(description = "Destination file path. Absolute or relative to the workspace root.")]
    path: String,
    #[field(description = "The whole content the file will have.")]
    content: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct EditArgs {
    #[field(description = "File to edit. Absolute or relative to the workspace root.")]
    path: String,
    #[field(
        description = "Text to replace, copied from a `read` result without its `N: ` line-number prefixes. Must occur once in the file."
    )]
    old_str: String,
    #[field(description = "Text that takes its place.")]
    new_str: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct BashArgs {
    #[field(
        description = "Shell command line, run with bash from the workspace root (/bin/bash, else $SHELL, else /bin/sh; bash 3.2 on macOS: no mapfile or declare -A). A `cd` persists to later calls, not out of the workspace."
    )]
    command: String,
    #[field(
        description = "True starts the command in the background and returns after 2 s, or as \
                       soon as it ends: for test suites, builds and servers. Then `wait`. One \
                       background job at a time."
    )]
    background: Option<bool>,
}

/// `wait` and `stop` take nothing: they act on the session's one job.
#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct NoArgs {}

/// The model-facing arguments are the few a small model fills in reliably:
/// the pattern, where to look, case, and regex. Whole-word matching, context
/// lines, globs and the hit limit stay in the search engine
/// ([`tools::text_search::TextSearchArgsRef`]) at their defaults; a model that
/// still sends one of them is ignored, not rejected.
#[derive(Debug, Clone, Deserialize, ToolArgs)]
pub(crate) struct TextSearchArgs {
    #[field(
        description = "Text to find. A literal substring by default; a regular expression when `regex` is true."
    )]
    pattern: String,
    #[field(description = "Treat `pattern` as a regular expression (default false).")]
    #[serde(default)]
    regex: bool,
    #[field(description = "Case-insensitive matching (default false).")]
    #[serde(default)]
    case_insensitive: bool,
    #[field(
        description = "Directory or file to search, relative to the workspace root, or absolute for a project's other folder. Defaults to all folders."
    )]
    path: Option<String>,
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
        canonical,
        description = "Read a file. Returns its lines as `N: text`; a range can be requested \
                       with `start_line` and `end_line`. For a directory, lists its entries.",
        read_only
    )]
    #[tracing::instrument(name = "tool.read", skip_all, fields(tool.path = %args.path))]
    async fn read(
        &self,
        ctx: CapabilityContext,
        args: ReadArgs,
    ) -> Result<ToolResponse<ReadData>, String> {
        let record = changes::ChangeRecord::of(&ctx, &self.inner.workspace).await;
        let on_disk = self
            .inner
            .resolve(std::path::Path::new(&args.path))
            .display()
            .to_string();
        let misplaced =
            tools::read::misplaced_spill(&self.inner, ctx.session_layout().as_ref(), &args.path)
                .await;
        let response = match misplaced {
            Some(refused) => refused,
            None => {
                tools::read::run_read(
                    &self.inner,
                    &record,
                    args.path,
                    args.start_line,
                    args.end_line,
                )
                .await
            }
        };
        // A `read` that ends with a shell line to run: `bash` does not tell the
        // model to use `read` for the very line `read` asked for.
        ctx.session
            .state
            .get_or_insert_with(
                state::STATE_OWNER,
                tools::shell_hint::SLOT_NAME,
                tools::shell_hint::ShellHint::default,
            )
            .record_read(
                &ctx.run.id,
                &on_disk,
                tools::read::names_a_shell_line(&response),
            );
        Ok(response)
    }

    #[tool(
        name = "write",
        canonical,
        display_only(before, after, truncated, unchanged),
        description = "Create a file, or replace an existing file entirely, with `content`. Not for \
                       changing part of a file: use `edit` for that."
    )]
    #[tracing::instrument(name = "tool.write", skip_all, fields(tool.path = %args.path))]
    async fn write(
        &self,
        ctx: CapabilityContext,
        args: WriteArgs,
    ) -> Result<ToolResponse<WriteData>, String> {
        let record = changes::ChangeRecord::of(&ctx, &self.inner.workspace).await;
        Ok(tools::write::run_write(&self.inner, &record, args.path, args.content).await)
    }

    #[tool(
        name = "edit",
        canonical,
        display_only(before, after, truncated),
        description = "Change part of a file: replace `old_str` with `new_str`. Copy `old_str` from the \
                       lines `read` returned; it must occur once in the file (whitespace and line \
                       breaks need not match exactly)."
    )]
    #[tracing::instrument(name = "tool.edit", skip_all, fields(tool.path = %args.path))]
    async fn edit(
        &self,
        ctx: CapabilityContext,
        args: EditArgs,
    ) -> Result<ToolResponse<EditData>, String> {
        let record = changes::ChangeRecord::of(&ctx, &self.inner.workspace).await;
        Ok(
            tools::edit::run_edit(&self.inner, &record, args.path, args.old_str, args.new_str)
                .await,
        )
    }

    #[tool(
        name = "bash",
        canonical,
        display_only(again),
        description = "Run a command in the workspace, such as a build, test, or script (e.g. \
                       `cargo test`). Not for reading or searching: use `read`, `text_search` \
                       and `repo_map`, which return complete results. A command still running \
                       after the foreground limit (60 s by default) becomes a background job: \
                       then `wait` for it."
    )]
    #[tracing::instrument(name = "tool.bash", skip_all, fields(tool.command = %format::truncate_chars(&args.command, 200)))]
    async fn bash(
        &self,
        ctx: CapabilityContext,
        args: BashArgs,
    ) -> Result<ToolResponse<BashData>, String> {
        let mode = tools::bash::Mode::Model {
            background: args.background.unwrap_or(false),
        };
        Ok(tools::bash::run_bash(&self.inner, &ctx, args.command, mode).await)
    }

    #[tool(
        name = "wait",
        canonical,
        display_only(of_job),
        description = "Wait for the background job `bash` left running, up to the foreground limit \
                       (60 s by default). Returns its output and exit code when it ends, or \
                       its output so far with `still running`; it does not stop the job.",
        read_only
    )]
    #[tracing::instrument(name = "tool.wait", skip_all)]
    async fn wait(
        &self,
        ctx: CapabilityContext,
        args: NoArgs,
    ) -> Result<ToolResponse<BashData>, String> {
        let NoArgs {} = args;
        Ok(tools::jobs::run_wait(&self.inner, &ctx).await)
    }

    #[tool(
        name = "stop",
        canonical,
        display_only(of_job),
        description = "Stop the background job `bash` left running: it and everything it started \
                       are killed. Returns the output it wrote.",
        read_only
    )]
    #[tracing::instrument(name = "tool.stop", skip_all)]
    async fn stop(
        &self,
        ctx: CapabilityContext,
        args: NoArgs,
    ) -> Result<ToolResponse<BashData>, String> {
        let NoArgs {} = args;
        Ok(tools::jobs::run_stop(&self.inner, &ctx).await)
    }

    #[tool(
        name = "text_search",
        canonical,
        description = "Find text in the workspace's files. Each match comes back as `file:line: text`. \
                       Give a plain string, or set `regex` to true for a regular expression.",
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
        let workspace = self.inner.workspace.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = span.entered();
            tools::text_search::run_text_search_in(
                &workspace,
                tools::text_search::TextSearchArgsRef {
                    pattern: &args.pattern,
                    regex: args.regex,
                    case_insensitive: args.case_insensitive,
                    whole_word: false,
                    context: None,
                    include_globs: Vec::new(),
                    exclude_globs: Vec::new(),
                    path_arg: args.path.as_deref(),
                    limit: None,
                },
            )
        })
        .await
        .map_err(|error| format!("text_search worker failed: {error}"))
    }
}

#[cfg(test)]
mod cap_metadata_tests;
#[cfg(test)]
mod two_folder_tests;
