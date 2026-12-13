//! Local I/O capability — the OS-backed default backend. It is the local
//! implementation of the `Slot("io")` tool surface: `read`/`write`/`edit`/`bash`
//! (filesystem + shell) plus `text_search` (ripgrep content search), operating
//! on the *local* checkout via the bundled `search` module.
//!
//! Single concept: [`LocalIo`]. It implements
//! [`capabilities_core::Capability`] with `kind = Slot("io")`, so it sits in the
//! slot the user picks via `/capabilities`. A future `capability-io-docker`
//! would be a sibling crate with the same `Slot("io")` — only one of them is
//! loaded per session, which is what guarantees the local file/shell tools here
//! are never exposed when a non-local backend is active.
//!
//! The bundled `search` module (ast-grep + ripgrep over the gitignore-aware walker)
//! also backs the structural code-intelligence tools — `repo_map`/`ast_search` —
//! but those are *advertised* by the sibling `capability-code` crate, which
//! reaches this backend through `CodeIntelligence` (it depends on this crate
//! only in its tests). The search module lives here (the backend) so a
//! non-local backend would supply its own.
//!
//! Internally the capability owns its workspace roots behind an `Arc<Inner>`
//! (see the `state` module), while per-session bash cwd tracking lives in the
//! per-session capability context state (kept by the bundle, keyed by session
//! id) so rebuilding this capability does not reset shell location.

mod changes;
mod format;
#[cfg(test)]
mod golden_schemas;
mod response;
pub mod sandbox;
mod search;
mod shell;
mod state;
mod test_output;
mod tools;
mod working_set;

// Public library surface for the sibling `capability-code` crate: the
// code-intelligence implementations (built on this crate's `search` module) plus
// their typed payloads. `capability-code` advertises the tools; the impl lives
// here with the search module.
pub use changes::recorded_paths;
pub use tools::ast_search::{run_ast_search, AstSearchData};
pub use tools::detect_languages::{
    run_detect_languages, EcosystemMarker, LanguageStat, LanguagesData,
};
pub use tools::repo_map::{run_repo_map, RepoMapData};

/// The `summary` of a `detect_languages` result for the workspace root: one
/// line of languages and ecosystems, within the summary limit. `None` if
/// detection errored. Cheap (a gitignore-aware extension scan). Nothing in the
/// workspace calls it.
#[must_use]
pub fn project_language_summary(workspace_dirs: &[PathBuf]) -> Option<String> {
    run_detect_languages(workspace_dirs, None)
        .data
        .map(|data| data.summary_line())
}

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
/// The sandbox's settings are saved under the same name.
pub const ID: &str = capabilities_core::sandbox::CAPABILITY;

/// Build the io capability for the registry, on the process's folder.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(LocalIo::new())
}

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
use crate::tools::text_search::TextSearchData;
use state::Inner;

/// The local OS-backed sandbox capability. Wraps an `Arc<Inner>` so the
/// tool closures the agent invokes can share state cheaply.
#[derive(Clone)]
pub struct LocalIo {
    inner: Arc<Inner>,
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
struct ReadArgs {
    #[field(description = "File path. Absolute or relative to the workspace root.")]
    path: String,
    #[field(description = "1-indexed first line to read (inclusive). Defaults to 1.")]
    start_line: Option<i64>,
    #[field(description = "1-indexed last line to read (inclusive). Defaults to end of file.")]
    end_line: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
struct WriteArgs {
    #[field(description = "Destination file path. Absolute or relative to the workspace root.")]
    path: String,
    #[field(description = "The whole content the file will have.")]
    content: String,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
struct EditArgs {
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
struct BashArgs {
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
struct NoArgs {}

/// The model-facing arguments are the few a small model fills in reliably:
/// the pattern, where to look, case, and regex. Whole-word matching, context
/// lines, globs and the hit limit stay in the search engine
/// ([`tools::text_search::TextSearchArgsRef`]) at their defaults; a model that
/// still sends one of them is ignored, not rejected.
#[derive(Debug, Clone, Deserialize, ToolArgs)]
struct TextSearchArgs {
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            let _g = span.entered();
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
        .map_err(|e| format!("text_search worker failed: {e}"))
    }
}

/// A project's sources are the io capability's workspace folders
/// (`docs/design/projects.md`): the first is where relative paths and the
/// shell start, and every one may be read and written by absolute path.
#[cfg(test)]
mod two_folder_tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use crate::state::{BashOutput, ReadOutput, MAX_FILE_BYTES};
    use std::path::Path;
    use std::time::Duration;

    fn file(read: ReadOutput) -> Vec<u8> {
        match read {
            ReadOutput::File(bytes) => bytes,
            other => panic!("not a file: {other:?}"),
        }
    }

    #[tokio::test]
    async fn every_folder_is_reachable_and_the_first_is_where_paths_start() {
        let (a, b, outside) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let io = LocalIo::with_workspace(vec![a.path().to_path_buf(), b.path().to_path_buf()])
            .unwrap()
            .without_sandbox();
        let inner = &io.inner;

        let in_b = b.path().join("lib.rs");
        inner.write(&in_b, b"in b").await.unwrap();
        assert_eq!(std::fs::read(&in_b).unwrap(), b"in b");
        assert_eq!(
            file(inner.read(&in_b, MAX_FILE_BYTES).await.unwrap()),
            b"in b"
        );

        inner.write(Path::new("main.rs"), b"in a").await.unwrap();
        assert_eq!(std::fs::read(a.path().join("main.rs")).unwrap(), b"in a");
        assert!(!b.path().join("main.rs").exists(), "relative is under a");

        // A path under neither folder is the permission gate's to decide,
        // before the call runs: the tool reads and writes it as it is.
        let notes = outside.path().join("notes.txt");
        std::fs::write(&notes, b"beside").unwrap();
        assert_eq!(
            file(inner.read(&notes, MAX_FILE_BYTES).await.unwrap()),
            b"beside"
        );
        let new = outside.path().join("new").join("file.json");
        inner.write(&new, b"{}").await.unwrap();
        assert_eq!(std::fs::read(&new).unwrap(), b"{}");

        let ctx = CapabilityContext::detached();
        let pwd = |out: BashOutput| PathBuf::from(out.stdout.trim());
        let started = inner
            .bash(&ctx, "pwd", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(pwd(started), a.path().canonicalize().unwrap());
        // A `cd` into the second folder stays: it is inside the workspace.
        let cd = format!("cd {}", b.path().display());
        inner.bash(&ctx, &cd, Duration::from_secs(5)).await.unwrap();
        let moved = inner
            .bash(&ctx, "pwd", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(pwd(moved), b.path().canonicalize().unwrap());
    }

    /// A source that is not there (a disk not mounted) takes nothing from the
    /// others: the first folder still reads and writes.
    #[tokio::test]
    async fn a_missing_second_folder_leaves_the_first_working() {
        let (a, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // Beside the first folder, not inside it, so the first grants nothing
        // under it.
        let missing = elsewhere.path().join("gone");
        let io = LocalIo::with_workspace(vec![a.path().to_path_buf(), missing]).unwrap();
        io.inner.write(Path::new("x.txt"), b"x").await.unwrap();
        assert_eq!(
            file(
                io.inner
                    .read(Path::new("x.txt"), MAX_FILE_BYTES)
                    .await
                    .unwrap()
            ),
            b"x"
        );
    }
}

#[cfg(test)]
mod cap_metadata_tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use capabilities_core::Capability;

    /// The io capability's instructions are the one place the tool boundaries
    /// are written: each of its five tools is named in the workflow step where
    /// the model uses it.
    #[test]
    fn instructions_name_each_tool_in_its_workflow_step() {
        let steps = LocalIo::new().instructions();
        let text = |step: WorkflowStep| -> String {
            steps
                .iter()
                .filter(|i| i.step == step)
                .map(|i| i.text.as_str())
                .collect()
        };
        let inspect = text(WorkflowStep::Inspect);
        assert!(inspect.contains("`read`") && inspect.contains("`text_search`"));
        assert!(
            inspect
                .contains("not with `cat` in `bash`: `edit` works from the lines `read` returned"),
            "looking at files is an inspect rule, said where the model looks: {inspect}"
        );
        assert!(
            inspect.contains("`read` only a path the user gave or a tool result showed")
                && inspect.contains("`read` its folder first")
                && inspect.contains("Do not guess a path from another language's habits"),
            "the model reads only paths it has seen: {inspect}"
        );
        assert!(
            !inspect.contains("sandbox"),
            "where the commands run is said under test: {inspect}"
        );
        let modify = text(WorkflowStep::Modify);
        assert!(modify.contains("`edit`") && modify.contains("`write`"));
        assert!(modify.contains("copy `old_str` exactly from the numbered lines a `read` returned"));
        let test = text(WorkflowStep::Test);
        assert_eq!(test, "`bash` runs builds, tests and scripts.");
        assert!(
            !test.contains("`read`"),
            "the boundary is said once, in inspect: {test}"
        );
        assert!(text(WorkflowStep::Report).is_empty());
    }

    /// A 7B-14B model stumbles on wide schemas: it repeats default values on
    /// every call and mixes `path` up with the glob parameters. The
    /// `text_search` wire schema stays at four arguments, the pattern the only
    /// required one.
    #[test]
    fn text_search_schema_stays_narrow() {
        let tools = LocalIo::new().tools();
        let def = &tools
            .iter()
            .find(|t| t.def.name == "text_search")
            .expect("text_search is advertised")
            .def;
        let params = def.parameters["properties"]
            .as_object()
            .expect("an object schema");
        let mut names: Vec<&str> = params.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["case_insensitive", "path", "pattern", "regex"]);
        assert_eq!(def.parameters["required"], serde_json::json!(["pattern"]));
    }

    /// The words the model reads of `text_search` and of `bash`'s `background`.
    #[test]
    fn the_model_facing_text_of_text_search_and_the_bash_background() {
        let tools = LocalIo::new().tools();
        let def = |name: &str| {
            &tools
                .iter()
                .find(|t| t.def.name == name)
                .expect("the tool is advertised")
                .def
        };
        assert_eq!(
            def("text_search").description,
            "Find text in the workspace's files. Each match comes back as `file:line: text`. Give a plain string, or set `regex` to true for a regular expression."
        );
        assert_eq!(
            def("bash").parameters["properties"]["background"]["description"],
            "True starts the command in the background and returns after 2 s, or as soon as it ends: for test suites, builds and servers. Then `wait`. One background job at a time."
        );
        assert!(
            def("bash").parameters["properties"]
                .get("timeout")
                .is_none(),
            "how long a call stays on a command is the harness's, not an argument"
        );
    }

    /// A `read` that ends with a shell line to run, and the `bash` result of
    /// that line: the hint to use the structured tools is not said of it, nor
    /// used up. The next command that only reads gets it, once, and a line that
    /// writes a file never does. End to end through the tools' own handlers.
    #[tokio::test]
    async fn bash_does_not_hint_at_the_shell_line_a_read_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.log");
        std::fs::write(&big, vec![b'x'; 1_000_001]).unwrap();
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .unwrap()
            .without_sandbox();
        let mut ctx = CapabilityContext::detached();
        ctx.run.id = Arc::from("turn-1");
        let tools = io.tools();
        let call = |name: &'static str, args: serde_json::Value| {
            let tool = tools.iter().find(|t| t.def.name == name).unwrap();
            let ctx = ctx.clone();
            async move {
                let out = (tool.handler)(ctx, args).await.unwrap();
                serde_json::from_str::<serde_json::Value>(&out).unwrap()
            }
        };
        let hint_of = |out: &serde_json::Value| out["data"]["inspection_hint"].is_string();

        // Too large for `read`: the result asks for a line with `bash`.
        let read = call("read", serde_json::json!({"path": "big.log"})).await;
        assert!(read["next"].as_str().unwrap().contains("`bash`"), "{read}");
        let line = format!("grep -n ERROR '{}'", big.display());
        let asked = call("bash", serde_json::json!({"command": line})).await;
        assert!(!hint_of(&asked), "{asked}");
        // A variant of that line, with the path another way, is that line too.
        let ranged = format!("head -n 400 \"{}\" | tail -n 200", big.display());
        assert!(!hint_of(
            &call("bash", serde_json::json!({"command": ranged})).await
        ));
        // A line that writes a file is never an inspection.
        let written = call(
            "bash",
            serde_json::json!({"command": "cat > out.txt << 'EOF'\nx\nEOF"}),
        )
        .await;
        assert!(!hint_of(&written), "{written}");
        // The first command that only reads gets the hint; the second does not.
        assert!(hint_of(
            &call("bash", serde_json::json!({"command": "ls"})).await
        ));
        assert!(!hint_of(
            &call("bash", serde_json::json!({"command": "ls -la"})).await
        ));
    }

    /// The permission gate reads the text a `write` and an `edit` put in a file
    /// by these argument names (`capabilities_core`): the tools must still take
    /// them.
    #[test]
    fn the_gates_argument_names_are_the_tools() {
        let tools = LocalIo::new().tools();
        let args = |name: &str| -> Vec<String> {
            let def = &tools
                .iter()
                .find(|t| t.def.name == name)
                .expect("the tool is advertised")
                .def;
            def.parameters["properties"]
                .as_object()
                .expect("an object schema")
                .keys()
                .cloned()
                .collect()
        };
        for name in ["read", "write", "edit"] {
            assert!(args(name).contains(&capabilities_core::PATH_ARG.to_string()));
        }
        assert!(args("write").contains(&capabilities_core::CONTENT_ARG.to_string()));
        assert!(args("edit").contains(&capabilities_core::REPLACEMENT_ARG.to_string()));
    }

    /// A file's content before and after a write or an edit is for the
    /// frontend's diff: the model's copy of the result goes without it, and
    /// without the flag that says the copies were capped.
    #[test]
    fn write_and_edit_declare_their_diff_copies_display_only() {
        let io = LocalIo::new();
        assert_eq!(
            io.write_tool().def.display_only,
            ["before", "after", "truncated", "unchanged"]
        );
        assert_eq!(
            io.edit_tool().def.display_only,
            ["before", "after", "truncated"]
        );
        assert!(io.read_tool().def.display_only.is_empty());
    }

    /// That a `bash` result is the status of a job's command sent again, not
    /// a new run, is for the frontends' tie of that step to the job's first
    /// step: the model's copy goes without it.
    #[test]
    fn bash_declares_the_status_repeat_display_only() {
        assert_eq!(LocalIo::new().bash_tool().def.display_only, ["again"]);
    }

    /// The number of the job a `wait` or a `stop` is about is for the
    /// frontend's link to the step that started it: the model's copy goes
    /// without it, and `job` keeps its one meaning for the model, a job that
    /// still runs.
    #[test]
    fn wait_and_stop_declare_the_job_they_are_about_display_only() {
        let io = LocalIo::new();
        assert_eq!(io.wait_tool().def.display_only, ["of_job"]);
        assert_eq!(io.stop_tool().def.display_only, ["of_job"]);
    }

    /// Every sandbox tool must carry a non-empty description: a tool whose
    /// `#[tool(...)]` omits `description` fails here. A parameter field without
    /// its `#[field(description)]` does not compile (`ToolArgs`).
    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&LocalIo::new().tools()).unwrap();
        capabilities_core::check_tool_display(&LocalIo::new().tools()).unwrap();
    }

    /// The welcome names the workspace's languages, most files first.
    #[test]
    fn languages_are_named_most_files_first() {
        let root = tempfile::tempdir().unwrap();
        for file in ["a.rs", "b.rs", "c.py"] {
            std::fs::write(root.path().join(file), "x").unwrap();
        }
        let io = LocalIo::with_workspace(vec![root.path().to_path_buf()]).unwrap();
        let languages = Provided::of(&io)
            .take::<dyn CodeIntelligence>()
            .unwrap()
            .languages();
        assert_eq!(languages.first().map(String::as_str), Some("rust"));
        assert!(languages.iter().any(|language| language == "python"));
    }

    #[test]
    fn empty_workspace_is_rejected_without_panicking() {
        let error = LocalIo::with_workspace(Vec::new())
            .err()
            .expect("empty roots must be rejected");
        assert_eq!(error, LocalIoBuildError::EmptyWorkspace);
    }
}
