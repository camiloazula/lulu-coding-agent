//! `capability-code` — structural code intelligence: `repo_map` (a workspace
//! symbol overview), `detect_languages` (repo language/ecosystem identity), and
//! `ast_search` (ast-grep structural search).
//!
//! This is the *tool surface* (the toggleable capability the user sees in
//! `/capabilities`). The active I/O capability supplies the implementation
//! through [`capabilities_core::CodeIntelligence`], so local, container, and
//! remote backends can each analyze the files they actually own without this
//! crate depending on a concrete backend.
//!
//! All three tools are `read_only` (no mutation → no approval prompt) and use
//! the active I/O backend injected through `CapabilityResources`.
//!
//! Only `repo_map` is advertised with its schema every request: it opens most
//! sessions, and its map now folds to one row per directory when it would not
//! fit the result budget. `detect_languages` and `ast_search` are `deferred`.
//! A deferred tool is not invisible: the tool-search note names it with a
//! one-liner every request, and a call by name loads it; what it costs is the
//! schema, until first use. `detect_languages` takes nothing a model has to
//! guess, and the workspace context already puts the repo's languages in every
//! request, so advertised it only earned a reflex call at the start of a turn
//! (ten of ten calls on record were step one) and a language percentage in
//! the answer. `ast_search` has the heaviest schema and is a specialist a weak
//! model misuses (`text_search` covers the common need), so it is loaded on
//! demand by stronger models that do reach for `search_tools`.

use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{
    AstSearchRequest, Capability, CapabilityContext, CapabilityResources, CodeIntelligence,
    DetectLanguagesRequest, Instruction, RawEnvelope, RepoMapRequest, WorkflowStep,
};
use model::Tool;
use serde::Deserialize;
use tool_macro::{tool, ToolArgs};

#[cfg(test)]
mod golden_schemas;

#[derive(Clone, Default)]
pub struct CodeCapability {
    backend: Arc<RwLock<Option<Arc<dyn CodeIntelligence>>>>,
}

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(CodeCapability::default())
}

#[async_trait]
impl Capability for CodeCapability {
    fn name(&self) -> &'static str {
        "code"
    }

    fn description(&self) -> &'static str {
        "Structural code search"
    }

    fn bind_resources(&self, resources: &CapabilityResources) {
        *self.backend.write().unwrap_or_else(PoisonError::into_inner) =
            resources.code_intelligence();
    }

    fn instructions(&self) -> Vec<Instruction> {
        vec![Instruction::new(
            WorkflowStep::Inspect,
            include_str!("prompts/INSPECT.md").trim(),
        )
        .first()]
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        // `repo_map` is advertised; one line of the tool-search note names the
        // two deferred tools.
        let mut deferred = [self.ast_search_tool(), self.detect_languages_tool()];
        for tool in &mut deferred {
            tool.def.group =
                Some("search code by its syntax tree, and list the workspace's languages");
        }
        let mut tools = vec![self.repo_map_tool()];
        tools.extend(deferred);
        tools
    }
}

// ── Tool argument types ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, ToolArgs)]
struct RepoMapArgs {
    #[field(
        description = "Directory to scan, relative to the workspace root. Defaults to the workspace root."
    )]
    path: Option<String>,
    #[field(
        description = "Languages to scan, e.g. `[\"rust\", \"typescript\"]`. Empty scans the default languages, not all; an unknown name is dropped."
    )]
    #[serde(default)]
    languages: Vec<String>,
    #[field(
        description = "Max hits per language pattern (default 200); past it the map is `truncated`. Raise for very large repos."
    )]
    limit_per_pattern: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
struct DetectLanguagesArgs {
    #[field(
        description = "Directory to scan, relative to the workspace root. Defaults to the workspace root."
    )]
    path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToolArgs)]
struct AstSearchArgs {
    #[field(
        description = "ast-grep pattern in the source language's syntax. Use $NAME for captures, $$$ for wildcards."
    )]
    pattern: String,
    #[field(
        description = "Language identifier: rust, python, typescript, tsx, javascript, go, ruby, java, cpp, c, csharp, bash, lua, php, scala, swift, kotlin, html, css, json, yaml, elixir, haskell, nix, solidity, hcl. Aliases like `rs` work; any other name is an error."
    )]
    language: String,
    #[field(
        description = "Directory to search, relative to the workspace root. Defaults to the workspace root."
    )]
    path: Option<String>,
    #[field(description = "Max hits to return (default 50; larger values are lowered to 500).")]
    limit: Option<usize>,
}

// ── Tools ───────────────────────────────────────────────────────────────────

impl CodeCapability {
    fn backend(&self) -> Result<Arc<dyn CodeIntelligence>, String> {
        self.backend
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                "code intelligence is unavailable: no active I/O backend provides it".into()
            })
    }

    #[tool(
        name = "repo_map",
        canonical,
        description = "Structural overview of the workspace: public symbols (functions, classes, methods, types) grouped by file. Optionally narrow to a path or specific languages. On a large workspace a map of the root comes back as one row per directory with counts; call again with `path` set to one directory to list its symbols.",
        read_only
    )]
    #[tracing::instrument(name = "tool.repo_map", skip_all)]
    async fn repo_map(&self, args: RepoMapArgs) -> Result<RawEnvelope<serde_json::Value>, String> {
        self.backend()?
            .repo_map(RepoMapRequest {
                path: args.path,
                languages: args.languages,
                limit_per_pattern: args.limit_per_pattern,
            })
            .await
            .map(RawEnvelope::new)
    }

    #[tool(
        name = "detect_languages",
        canonical,
        description = "Identify the programming languages and package or build ecosystems across the workspace. Use this to understand the project's tech stack and build tools.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.detect_languages", skip_all)]
    async fn detect_languages(
        &self,
        args: DetectLanguagesArgs,
    ) -> Result<RawEnvelope<serde_json::Value>, String> {
        self.backend()?
            .detect_languages(DetectLanguagesRequest { path: args.path })
            .await
            .map(RawEnvelope::new)
    }

    #[tool(
        name = "ast_search",
        canonical,
        description = "Structural code search with an ast-grep pattern. Patterns look like real code in the chosen language, with $NAME for single-node captures and $$$ for zero-or-more wildcards. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TS named exports). Returns matched nodes with file:line context.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.ast_search", skip_all, fields(tool.language = %args.language, tool.pattern = %args.pattern))]
    async fn ast_search(
        &self,
        args: AstSearchArgs,
    ) -> Result<RawEnvelope<serde_json::Value>, String> {
        self.backend()?
            .ast_search(AstSearchRequest {
                pattern: args.pattern,
                language: args.language,
                path: args.path,
                limit: args.limit,
            })
            .await
            .map(RawEnvelope::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::{Mutex, PoisonError};

    use capabilities_core::ToolIdentity;
    use capability_io::LocalIo;

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&CodeCapability::default().tools()).unwrap();
        capabilities_core::check_tool_display(&CodeCapability::default().tools()).unwrap();
    }

    /// The `repo_map` advice is this capability's, in the inspect step, not the
    /// base prompt's: with `code` disabled the model must not be told to use
    /// `repo_map`.
    #[test]
    fn instructions_tell_the_model_to_start_with_repo_map() {
        let steps = CodeCapability::default().instructions();
        assert_eq!(steps.len(), 1, "{steps:?}");
        assert_eq!(steps[0].step, WorkflowStep::Inspect);
        assert!(steps[0].text.contains("`repo_map`"), "{steps:?}");
        assert!(steps[0]
            .text
            .contains("start a question about the repository"));
    }

    #[test]
    fn code_tools_are_read_only_with_only_repo_map_advertised() {
        let tools = CodeCapability::default().tools();
        let names: Vec<&str> = tools.iter().map(|t| t.def.name.as_str()).collect();
        assert_eq!(names, ["repo_map", "ast_search", "detect_languages"]);
        // All code-intel tools are read_only (no mutation → no approval prompt).
        assert!(
            tools.iter().all(|t| t.read_only),
            "code tools are read_only"
        );
        // Only repo_map carries its schema every request; detect_languages
        // (nothing to guess, languages already in the workspace context) and
        // the specialist ast_search are named in the note and loaded on call.
        for t in &tools {
            let expect_deferred = t.def.name != "repo_map";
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
            .chain(CodeCapability::default().tools())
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

    struct RecordingBackend {
        repo_map_request: Mutex<Option<RepoMapRequest>>,
    }

    #[async_trait]
    impl CodeIntelligence for RecordingBackend {
        async fn repo_map(&self, request: RepoMapRequest) -> Result<serde_json::Value, String> {
            *self
                .repo_map_request
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(request);
            Ok(serde_json::json!({"backend": "recording"}))
        }

        async fn detect_languages(
            &self,
            _request: DetectLanguagesRequest,
        ) -> Result<serde_json::Value, String> {
            Err("unused in code adapter test".to_string())
        }

        async fn ast_search(
            &self,
            _request: AstSearchRequest,
        ) -> Result<serde_json::Value, String> {
            Err("unused in code adapter test".to_string())
        }
    }

    #[tokio::test]
    async fn repo_map_delegates_to_the_bound_io_service() {
        let backend = Arc::new(RecordingBackend {
            repo_map_request: Mutex::new(None),
        });
        let cap = CodeCapability::default();
        cap.bind_resources(&CapabilityResources::new(Some(backend.clone())));
        let tool = cap
            .tools()
            .into_iter()
            .find(|tool| tool.def.name == ToolIdentity::RepoMap.as_str())
            .expect("repo_map tool");

        let output = (tool.handler)(
            CapabilityContext::detached(),
            serde_json::json!({
                "path": "src",
                "languages": ["rust"],
                "limit_per_pattern": 17
            }),
        )
        .await
        .expect("bound backend succeeds");

        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&output).unwrap(),
            serde_json::json!({"backend": "recording"})
        );
        let request = backend
            .repo_map_request
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .expect("request reached backend");
        assert_eq!(request.path.as_deref(), Some("src"));
        assert_eq!(request.languages, ["rust"]);
        assert_eq!(request.limit_per_pattern, Some(17));
    }

    #[tokio::test]
    async fn code_tools_fail_cleanly_without_an_io_service() {
        let tool = CodeCapability::default()
            .tools()
            .into_iter()
            .find(|tool| tool.def.name == ToolIdentity::DetectLanguages.as_str())
            .expect("detect_languages tool");

        let error = (tool.handler)(CapabilityContext::detached(), serde_json::json!({}))
            .await
            .expect_err("an unbound capability cannot inspect a workspace");

        assert!(error.contains("no active I/O backend"));
    }
}
