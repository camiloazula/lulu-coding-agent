use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;

use crate::{PluginMcpServers, PluginSkillRoots, SessionMemory};

/// The canonical names of the languages `ast_search` and `repo_map` take, the
/// closed set the tools' schemas advertise as an `enum`. A backend accepts
/// each of them (and may accept aliases such as `rs`, which the schema does not
/// advertise); `capability-io`'s language table is checked against this list in
/// both directions, so the list and the backend cannot drift apart.
pub const CODE_LANGUAGES: &[&str] = &[
    "rust",
    "python",
    "typescript",
    "tsx",
    "javascript",
    "go",
    "ruby",
    "java",
    "c",
    "cpp",
    "csharp",
    "bash",
    "lua",
    "php",
    "scala",
    "swift",
    "kotlin",
    "html",
    "css",
    "json",
    "yaml",
    "elixir",
    "haskell",
    "nix",
    "solidity",
    "hcl",
];

/// The hits an `ast_search` returns when the call gives no `limit`.
pub const AST_SEARCH_DEFAULT_LIMIT: usize = 50;

/// The most hits an `ast_search` returns: a larger `limit` is lowered to it.
pub const AST_SEARCH_MAX_LIMIT: usize = 500;

/// Backend-neutral request for a structural repository map.
#[derive(Debug, Clone)]
pub struct RepoMapRequest {
    pub path: Option<String>,
    pub languages: Vec<String>,
    pub limit_per_pattern: Option<usize>,
}

/// Backend-neutral request for repository language/ecosystem detection.
#[derive(Debug, Clone)]
pub struct DetectLanguagesRequest {
    pub path: Option<String>,
}

/// Backend-neutral request for structural AST search.
#[derive(Debug, Clone)]
pub struct AstSearchRequest {
    pub pattern: String,
    pub language: String,
    pub path: Option<String>,
    pub limit: Option<usize>,
}

/// Code-intelligence service supplied by the active I/O backend.
///
/// Results are the canonical serialized tool-envelope value. Keeping the
/// backend-specific payload types behind this interface lets a local, remote,
/// or container I/O capability implement the same model-facing tools without
/// making `capability-code` depend on any concrete backend crate.
#[async_trait]
pub trait CodeIntelligence: Send + Sync + 'static {
    async fn repo_map(&self, request: RepoMapRequest) -> Result<serde_json::Value, String>;

    async fn detect_languages(
        &self,
        request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, String>;

    async fn ast_search(&self, request: AstSearchRequest) -> Result<serde_json::Value, String>;

    /// The one-line languages and ecosystems summary of the workspace root
    /// (the `summary` of a `detect_languages` result), or `None` when the
    /// backend has none. No caller uses it today. Implementations may do
    /// blocking work; a caller must keep it off the reactor.
    fn project_summary(&self) -> Option<String> {
        None
    }

    /// Short primary-language label for status surfaces. This may do blocking
    /// work and must be called from a blocking worker.
    fn primary_language(&self) -> Option<String> {
        None
    }

    /// The repository's language names, most files first (`rust`,
    /// `python`), for a frontend's welcome. This may do blocking work and
    /// must be called from a blocking worker.
    fn languages(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Typed resources contributed by loaded capabilities and injected into their
/// peers during bundle assembly.
#[derive(Clone, Default)]
pub struct CapabilityResources {
    code_intelligence: Option<Arc<dyn CodeIntelligence>>,
    workspace_dirs: Arc<[PathBuf]>,
    session_memory: Option<Arc<dyn SessionMemory>>,
    storage: Option<config::StorageDirs>,
    plugin_skill_roots: Option<Arc<dyn PluginSkillRoots>>,
    plugin_mcp_servers: Option<Arc<dyn PluginMcpServers>>,
    credentials: Option<Arc<dyn config::credentials::CredentialStore>>,
    guide_scope: config::GuideScope,
}

impl CapabilityResources {
    #[must_use]
    pub fn new(code_intelligence: Option<Arc<dyn CodeIntelligence>>) -> Self {
        Self {
            code_intelligence,
            workspace_dirs: Arc::from([]),
            session_memory: None,
            storage: None,
            plugin_skill_roots: None,
            plugin_mcp_servers: None,
            credentials: None,
            guide_scope: config::GuideScope::Primary,
        }
    }

    #[must_use]
    pub fn with_workspace_dirs(mut self, workspace_dirs: Vec<PathBuf>) -> Self {
        self.workspace_dirs = Arc::from(workspace_dirs);
        self
    }

    /// Whose guide files the session names and requires read: the project's
    /// `guides:` setting (`docs/design/projects.md`), which only the agent
    /// knows how to find. The primary's alone unless said.
    #[must_use]
    pub fn with_guide_scope(mut self, guide_scope: config::GuideScope) -> Self {
        self.guide_scope = guide_scope;
        self
    }

    /// The scope of the guide files (see [`Self::with_guide_scope`]).
    #[must_use]
    pub fn guide_scope(&self) -> config::GuideScope {
        self.guide_scope
    }

    #[must_use]
    pub fn with_session_memory(mut self, session_memory: Option<Arc<dyn SessionMemory>>) -> Self {
        self.session_memory = session_memory;
        self
    }

    /// Where the agent stores what it keeps outside the workspace, or `None`
    /// when it was given no storage and keeps nothing there.
    #[must_use]
    pub fn with_storage(mut self, storage: Option<config::StorageDirs>) -> Self {
        self.storage = storage;
        self
    }

    /// The plugin skill roots the plugins capability contributes, when it is
    /// loaded (see [`Capability::plugin_skill_roots`](crate::Capability::plugin_skill_roots)).
    #[must_use]
    pub fn with_plugin_skill_roots(mut self, roots: Option<Arc<dyn PluginSkillRoots>>) -> Self {
        self.plugin_skill_roots = roots;
        self
    }

    /// The plugin MCP servers the plugins capability contributes, when it is
    /// loaded (see [`Capability::plugin_mcp_servers`](crate::Capability::plugin_mcp_servers)).
    #[must_use]
    pub fn with_plugin_mcp_servers(mut self, servers: Option<Arc<dyn PluginMcpServers>>) -> Self {
        self.plugin_mcp_servers = servers;
        self
    }

    /// The store secrets are kept in (the OS keyring for lulu), when the
    /// client gave the agent one: where the MCP capability reads the secret a
    /// server is owed as it spawns. The client picks it, as it picks where
    /// provider keys are fetched from.
    #[must_use]
    pub fn with_credentials(
        mut self,
        credentials: Option<Arc<dyn config::credentials::CredentialStore>>,
    ) -> Self {
        self.credentials = credentials;
        self
    }

    /// The credential store (see [`Self::with_credentials`]).
    #[must_use]
    pub fn credentials(&self) -> Option<Arc<dyn config::credentials::CredentialStore>> {
        self.credentials.clone()
    }

    #[must_use]
    pub fn code_intelligence(&self) -> Option<Arc<dyn CodeIntelligence>> {
        self.code_intelligence.clone()
    }

    #[must_use]
    pub fn workspace_dirs(&self) -> Arc<[PathBuf]> {
        self.workspace_dirs.clone()
    }

    #[must_use]
    pub fn session_memory(&self) -> Option<Arc<dyn SessionMemory>> {
        self.session_memory.clone()
    }

    /// Where a plugin's skills are, when the plugins capability is loaded.
    #[must_use]
    pub fn plugin_skill_roots(&self) -> Option<Arc<dyn PluginSkillRoots>> {
        self.plugin_skill_roots.clone()
    }

    /// The MCP servers plugins add, when the plugins capability is loaded.
    #[must_use]
    pub fn plugin_mcp_servers(&self) -> Option<Arc<dyn PluginMcpServers>> {
        self.plugin_mcp_servers.clone()
    }

    /// The agent's storage directories (see [`Self::with_storage`]).
    #[must_use]
    pub fn storage(&self) -> Option<&config::StorageDirs> {
        self.storage.as_ref()
    }
}
