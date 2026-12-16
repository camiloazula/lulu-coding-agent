use async_trait::async_trait;
use model::ToolFault;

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
/// Results are the canonical serialized tool-envelope value; a failure is
/// the [`ToolFault`] the tool that asked answers with. Keeping the
/// backend-specific payload types behind this interface lets a local, remote,
/// or container I/O capability implement the same model-facing tools without
/// making `capability-code` depend on any concrete backend crate.
#[async_trait]
pub trait CodeIntelligence: Send + Sync + 'static {
    async fn repo_map(&self, request: RepoMapRequest) -> Result<serde_json::Value, ToolFault>;

    async fn detect_languages(
        &self,
        request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, ToolFault>;

    async fn ast_search(&self, request: AstSearchRequest) -> Result<serde_json::Value, ToolFault>;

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
