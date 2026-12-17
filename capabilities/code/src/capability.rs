//! The code capability: its type, `impl Capability`, and the three `#[tool]` methods, which
//! ask the active I/O backend's [`CodeIntelligence`].

use std::sync::{Arc, RwLock};

use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    AstSearchRequest, Capability, CapabilityContext, CapabilityResources, CodeIntelligence,
    DetectLanguagesRequest, Instruction, RawEnvelope, RepoMapRequest, WorkflowStep,
};
use model::{Tool, ToolFault};
use tool_macro::tool;

use crate::tools::{AstSearchArgs, DetectLanguagesArgs, RepoMapArgs};
use crate::ID;

/// Why a code tool could not ask anyone.
#[derive(Debug, thiserror::Error)]
pub enum CodeError {
    /// No I/O backend that is loaded answers for code intelligence.
    #[error("code intelligence is unavailable: no active I/O backend provides it")]
    Unavailable,
}

impl From<CodeError> for ToolFault {
    fn from(error: CodeError) -> Self {
        Self::failed(error)
    }
}

#[derive(Clone, Default)]
pub struct CodeCapability {
    backend: Arc<RwLock<Option<Arc<dyn CodeIntelligence>>>>,
}

impl Capability for CodeCapability {
    fn name(&self) -> &'static str {
        ID
    }

    fn description(&self) -> &'static str {
        "Structural code search"
    }

    fn bind_resources(&self, resources: &CapabilityResources) {
        *self.backend.write().recover_poisoned() = resources.get::<dyn CodeIntelligence>();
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

impl CodeCapability {
    fn backend(&self) -> Result<Arc<dyn CodeIntelligence>, CodeError> {
        self.backend
            .read()
            .recover_poisoned()
            .clone()
            .ok_or(CodeError::Unavailable)
    }

    #[tool(
        name = "repo_map",
        canonical,
        description = "List the workspace's public symbols (functions, classes, types) by file, each with its line. A large workspace comes back as directories with counts and some file names: call again with `path` set to one directory.",
        read_only
    )]
    #[tracing::instrument(name = "tool.repo_map", skip_all)]
    async fn repo_map(
        &self,
        args: RepoMapArgs,
    ) -> Result<RawEnvelope<serde_json::Value>, ToolFault> {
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
    ) -> Result<RawEnvelope<serde_json::Value>, ToolFault> {
        self.backend()?
            .detect_languages(DetectLanguagesRequest { path: args.path })
            .await
            .map(RawEnvelope::new)
    }

    #[tool(
        name = "ast_search",
        canonical,
        description = "Structural code search with an ast-grep pattern. The pattern is written as code of `language`, with `$NAME` for one node and `$$$` for any number of them. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TypeScript exports). For a plain name or string use `text_search`.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.ast_search", skip_all, fields(tool.language = %args.language, tool.pattern = %args.pattern))]
    async fn ast_search(
        &self,
        args: AstSearchArgs,
    ) -> Result<RawEnvelope<serde_json::Value>, ToolFault> {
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
