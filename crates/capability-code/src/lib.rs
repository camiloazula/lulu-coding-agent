//! `capability-code` — structural code intelligence: `repo_map` (a workspace
//! symbol overview), `detect_languages` (repo language/ecosystem identity), and
//! `ast_search` (ast-grep structural search).
//!
//! This is the *tool surface* (the toggleable capability the user sees in
//! `/capabilities`); the search engine + implementations live in
//! `capability-io` (with the gitignore-aware walker + ast-grep), exposed as
//! [`capability_io::run_repo_map`]/[`capability_io::run_ast_search`]/
//! [`capability_io::run_detect_languages`]. Keeping the engine in the io backend
//! (rather than here) means a non-local io backend would supply its own
//! analysis — code-intelligence follows where the files live.
//!
//! All three tools are `read_only` (no mutation → no approval prompt) and
//! resolve the workspace via `capabilities_core::workspace_dirs`, so this
//! capability is stateless. `repo_map` and `detect_languages` are ALWAYS-ON: a
//! weak model rarely calls `search_tools`, so deferring the everyday
//! understand-the-repo tools would make them invisible exactly when needed. Only
//! `ast_search` stays `deferred` — it has the heaviest schema and is a
//! specialist a weak model misuses (and `text_search` covers the common need),
//! so it's loaded on demand by stronger models that do reach for `search_tools`.

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use capability_io::{
    run_ast_search, run_detect_languages, run_repo_map, AstSearchData, LanguagesData, RepoMapData,
};
use model::Tool;
use schemars::JsonSchema;
use serde::Deserialize;
use tool_macro::tool;

#[derive(Clone)]
pub struct CodeCapability;

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(CodeCapability)
}

#[async_trait]
impl Capability for CodeCapability {
    fn name(&self) -> &'static str {
        "code"
    }

    fn description(&self) -> &'static str {
        "Structural code search."
    }

    fn instructions(&self) -> Option<String> {
        Some(include_str!("prompts/CODE.md").to_string())
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![
            self.repo_map_tool(),
            self.ast_search_tool(),
            self.detect_languages_tool(),
        ]
    }
}

// ── Tool argument types ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct RepoMapArgs {
    /// Directory to scan, relative to the workspace root. Defaults to the workspace root.
    path: Option<String>,
    /// Optional filter, e.g. `["rust", "typescript"]`. Empty = all supported languages found.
    #[serde(default)]
    languages: Vec<String>,
    /// Max hits per language pattern (default 200). Raise for very large repos.
    limit_per_pattern: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DetectLanguagesArgs {
    /// Directory to scan, relative to the workspace root. Defaults to the workspace root.
    path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct AstSearchArgs {
    /// ast-grep pattern in the source language's syntax. Use $NAME for captures, $$$ for wildcards.
    pattern: String,
    /// Language identifier: rust, python, typescript, javascript, go, ruby, java, cpp, c, csharp, bash, lua, php, scala, swift, kotlin, html, css, json, yaml, elixir, haskell, nix, solidity, hcl.
    language: String,
    /// Directory to search, relative to the workspace root. Defaults to the workspace root.
    path: Option<String>,
    /// Max hits to return (default 50).
    limit: Option<usize>,
}

// ── Tools ───────────────────────────────────────────────────────────────────

impl CodeCapability {
    #[tool(
        name = "repo_map",
        description = "Quick structural overview of the workspace: public functions, structs, classes, traits, interfaces, etc. grouped by file. Use this first for any 'explain this project' or 'where is X defined' question — it's faster and cheaper than bash grep. Optionally narrow to a path or specific languages.",
        read_only
    )]
    #[tracing::instrument(name = "tool.repo_map", skip_all)]
    async fn repo_map(&self, args: RepoMapArgs) -> Result<ToolResponse<RepoMapData>, String> {
        // The engine walks the tree + parses every file synchronously (blocking
        // std::fs + CPU-bound tree-sitter). Run it on the blocking pool so a
        // big-repo scan can't occupy an async worker; carry the tool span across
        // the thread hop so telemetry still attributes the work.
        let span = tracing::Span::current();
        tokio::task::spawn_blocking(move || {
            let _g = span.entered();
            run_repo_map(
                args.path.as_deref(),
                Some(args.languages),
                args.limit_per_pattern,
            )
        })
        .await
        .map_err(|e| format!("repo_map worker failed: {e}"))
    }

    #[tool(
        name = "detect_languages",
        description = "Identify what a repository actually IS: the programming languages it contains (ranked by file count) and its build/package ecosystems (Cargo, npm, Go, Python, …). gitignore-aware and skips tooling/config dirs, so a `.claude/` or `.idea/` folder never defines the project. Monorepo-aware: reports every language and one entry per ecosystem with where it lives. Call this FIRST for any 'what is this project / explain this repo' question — it grounds the project's identity in code, not config.",
        read_only
    )]
    #[tracing::instrument(name = "tool.detect_languages", skip_all)]
    async fn detect_languages(
        &self,
        args: DetectLanguagesArgs,
    ) -> Result<ToolResponse<LanguagesData>, String> {
        let span = tracing::Span::current();
        tokio::task::spawn_blocking(move || {
            let _g = span.entered();
            run_detect_languages(args.path.as_deref())
        })
        .await
        .map_err(|e| format!("detect_languages worker failed: {e}"))
    }

    #[tool(
        name = "ast_search",
        description = "Structural code search with an ast-grep pattern. Patterns look like real code in the chosen language, with $NAME for single-node captures and $$$ for zero-or-more wildcards. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TS named exports). Returns matched nodes with file:line context.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.ast_search", skip_all, fields(tool.language = %args.language, tool.pattern = %args.pattern))]
    async fn ast_search(&self, args: AstSearchArgs) -> Result<ToolResponse<AstSearchData>, String> {
        let span = tracing::Span::current();
        tokio::task::spawn_blocking(move || {
            let _g = span.entered();
            run_ast_search(
                &args.pattern,
                &args.language,
                args.path.as_deref(),
                args.limit,
            )
        })
        .await
        .map_err(|e| format!("ast_search worker failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    use capabilities_core::ToolIdentity;
    use capability_io::LocalIo;

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&CodeCapability.tools()).unwrap();
    }

    #[test]
    fn code_tools_are_read_only_with_only_ast_search_deferred() {
        let tools = CodeCapability.tools();
        let names: Vec<&str> = tools.iter().map(|t| t.def.name.as_str()).collect();
        assert_eq!(names, ["repo_map", "ast_search", "detect_languages"]);
        // All code-intel tools are read_only (no mutation → no approval prompt).
        assert!(
            tools.iter().all(|t| t.read_only),
            "code tools are read_only"
        );
        // repo_map + detect_languages are ALWAYS-ON (a weak model won't discover
        // them via search_tools); only the heavy, specialist ast_search defers.
        for t in &tools {
            let expect_deferred = t.def.name == "ast_search";
            assert_eq!(
                t.def.deferred, expect_deferred,
                "{} deferred should be {expect_deferred}",
                t.def.name
            );
        }
    }

    #[test]
    fn io_and_code_tool_names_match_canonical_identities() {
        let names: BTreeSet<String> = LocalIo::new()
            .tools()
            .into_iter()
            .chain(CodeCapability.tools())
            .map(|tool| tool.def.name)
            .collect();
        let expected: BTreeSet<String> = ToolIdentity::IO_CODE_ALL
            .iter()
            .copied()
            .map(ToolIdentity::as_str)
            .map(str::to_string)
            .collect();

        assert_eq!(names, expected);
        assert!(names.iter().all(|name| ToolIdentity::parse(name).is_some()));
    }
}
