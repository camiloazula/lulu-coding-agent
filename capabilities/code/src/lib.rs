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
    AST_SEARCH_MAX_LIMIT, CODE_LANGUAGES,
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
        description = "Languages to map, such as `[\"rust\", \"typescript\"]`. Omit for all the usual code languages."
    )]
    #[serde(default)]
    languages: Vec<String>,
    #[field(
        description = "Most symbols one language pattern may add (default 200). Raise it when the result says symbols are missing."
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
        description = "The ast-grep pattern, written as code of `language`. `$NAME` matches one node, `$$$` any number."
    )]
    pattern: String,
    #[field(
        description = "The language of the code to search.",
        values = CODE_LANGUAGES
    )]
    language: String,
    #[field(
        description = "Directory to search, relative to the workspace root. Defaults to the workspace root."
    )]
    path: Option<String>,
    #[field(
        description = "Most hits to return (default 50).",
        min = 1,
        max = AST_SEARCH_MAX_LIMIT
    )]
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
        description = "List the workspace's public symbols (functions, classes, types) by file, each with its line. A large workspace comes back as directories with counts: call again with `path` set to one directory.",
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
        description = "Structural code search with an ast-grep pattern. The pattern is written as code of `language`, with `$NAME` for one node and `$$$` for any number of them. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TypeScript exports). For a plain name or string use `text_search`.",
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

    use capabilities_core::{ToolIdentity, AST_SEARCH_DEFAULT_LIMIT};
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

    fn arguments_of(name: &str) -> serde_json::Value {
        CodeCapability::default()
            .tools()
            .into_iter()
            .find(|tool| tool.def.name == name)
            .unwrap_or_else(|| panic!("tool {name}"))
            .def
            .parameters
    }

    /// `ast_search`'s `language` is sent as an `enum` of the one list
    /// `capabilities-core` owns. `repo_map`, advertised on every request,
    /// carries no list: its `languages` items are plain strings, so the 26
    /// names are not paid for on each request.
    #[test]
    fn the_language_names_are_an_enum_on_ast_search_only() {
        let names = serde_json::json!(CODE_LANGUAGES);
        let ast = arguments_of("ast_search");
        assert_eq!(ast["properties"]["language"]["enum"], names, "{ast}");
        assert_eq!(ast["properties"]["language"]["type"], "string", "{ast}");
        let map = arguments_of("repo_map");
        assert_eq!(
            map["properties"]["languages"]["items"],
            serde_json::json!({"type": "string"}),
            "{map}"
        );
        assert_eq!(map["properties"]["languages"]["type"], "array", "{map}");
        // 26 names, and no alias among them.
        assert_eq!(CODE_LANGUAGES.len(), 26);
        for alias in ["rs", "py", "ts", "js", "golang", "c++"] {
            assert!(!CODE_LANGUAGES.contains(&alias), "{alias}");
        }
    }

    /// `limit`'s range is the constant the backend clamps with, in the schema.
    /// The schema carries no `default`: under `OpenAI` strict tools an optional
    /// field with a non-null default becomes required, and the model would
    /// have to invent a limit on every call. The default is said in the
    /// description, and is held to the constant here.
    #[test]
    fn the_limit_bounds_are_the_constants() {
        let ast = arguments_of("ast_search");
        let limit = &ast["properties"]["limit"];
        assert_eq!(limit["maximum"], serde_json::json!(AST_SEARCH_MAX_LIMIT));
        assert_eq!(limit["minimum"], serde_json::json!(1));
        assert!(limit.get("default").is_none(), "{limit}");
        assert_eq!(
            limit["description"],
            format!("Most hits to return (default {AST_SEARCH_DEFAULT_LIMIT}).")
        );
        assert!(
            !ast["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|name| name == "limit"),
            "{ast}"
        );
    }

    /// The discovery note shows a deferred tool's first sentence, cut at 100
    /// characters, so a description opens with a complete one-liner.
    #[test]
    fn a_description_opens_with_a_one_liner_the_discovery_note_can_show() {
        for tool in CodeCapability::default()
            .tools()
            .into_iter()
            .filter(|tool| tool.def.deferred)
        {
            let first = tool.def.description.split(". ").next().unwrap();
            assert!(first.chars().count() <= 100, "{}: {first}", tool.def.name);
        }
    }

    #[test]
    fn the_model_facing_text_of_ast_search_and_repo_map() {
        let tools = CodeCapability::default().tools();
        let description = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.def.name == name)
                .unwrap()
                .def
                .description
                .clone()
        };
        assert_eq!(
            description("ast_search"),
            "Structural code search with an ast-grep pattern. The pattern is written as code of `language`, with `$NAME` for one node and `$$$` for any number of them. Examples: `fn $NAME($$$) { $$$ }` (Rust functions), `class $NAME:` (Python classes), `export function $NAME` (TypeScript exports). For a plain name or string use `text_search`."
        );
        let ast = arguments_of("ast_search");
        assert_eq!(
            ast["properties"]["pattern"]["description"],
            "The ast-grep pattern, written as code of `language`. `$NAME` matches one node, `$$$` any number."
        );
        assert_eq!(
            ast["properties"]["language"]["description"],
            "The language of the code to search."
        );
        assert_eq!(
            description("repo_map"),
            "List the workspace's public symbols (functions, classes, types) by file, each with its line. A large workspace comes back as directories with counts: call again with `path` set to one directory."
        );
        let map = arguments_of("repo_map");
        assert_eq!(
            map["properties"]["languages"]["description"],
            "Languages to map, such as `[\"rust\", \"typescript\"]`. Omit for all the usual code languages."
        );
        assert_eq!(
            map["properties"]["limit_per_pattern"]["description"],
            "Most symbols one language pattern may add (default 200). Raise it when the result says symbols are missing."
        );
    }

    /// The real io backend behind the real tool handler, over this crate's own
    /// source: the path a call takes (loose-argument coercion, serde, then
    /// `parse_language`).
    async fn call_on_own_source(name: &str, args: serde_json::Value) -> serde_json::Value {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let io = Arc::new(LocalIo::with_workspace(vec![source]).expect("a workspace"));
        let cap = CodeCapability::default();
        cap.bind_resources(&CapabilityResources::new(Some(io)));
        let tool = cap
            .tools()
            .into_iter()
            .find(|tool| tool.def.name == name)
            .unwrap_or_else(|| panic!("tool {name}"));
        let output = (tool.handler)(CapabilityContext::detached(), args)
            .await
            .expect("the call decodes");
        serde_json::from_str(&output).expect("an envelope")
    }

    /// An alias is not advertised and is not refused: any case of `rs` is Rust,
    /// before and after the loose-argument coercion.
    #[tokio::test]
    async fn an_alias_of_a_language_works_end_to_end() {
        for alias in ["rs", "RS", "Rust"] {
            let envelope = call_on_own_source(
                "ast_search",
                serde_json::json!({"pattern": "pub fn register() -> $R { $$$ }", "language": alias}),
            )
            .await;
            assert_ne!(envelope["code"], "error", "{alias}: {envelope}");
            assert_eq!(envelope["data"]["count"], 1, "{alias}: {envelope}");
        }
        // The loose forms a weak model sends for the other arguments still
        // work beside the new schema: `"None"` for the optional limit.
        let envelope = call_on_own_source(
            "ast_search",
            serde_json::json!({
                "pattern": "pub fn register() -> $R { $$$ }",
                "language": "rs",
                "limit": "None"
            }),
        )
        .await;
        assert_ne!(envelope["code"], "error", "{envelope}");
        // `repo_map` takes the aliases in its list too.
        let map = call_on_own_source("repo_map", serde_json::json!({"languages": ["rs"]})).await;
        assert!(
            map["data"]["map"].as_str().unwrap().contains("lib.rs"),
            "{map}"
        );
    }

    /// An unknown language is an error for `ast_search` that lists the names
    /// to use, within the bytes an error keeps. `repo_map` drops an unknown
    /// name beside known ones, and when every name is unknown it is the same
    /// error: a map of nothing would read as "no code here".
    #[tokio::test]
    async fn an_unknown_language_is_an_error_that_lists_the_names() {
        let envelope = call_on_own_source(
            "ast_search",
            serde_json::json!({"pattern": "fn $NAME() {}", "language": "klingon"}),
        )
        .await;
        assert_eq!(envelope["code"], "error", "{envelope}");
        let error = envelope["error"].as_str().unwrap();
        assert!(error.contains("`klingon`"), "{error}");
        assert!(error.len() <= capabilities_core::MAX_ERROR_BYTES, "{error}");
        for name in CODE_LANGUAGES {
            assert!(error.contains(name), "`{name}` missing: {error}");
        }

        let map = call_on_own_source(
            "repo_map",
            serde_json::json!({"languages": ["klingon", "elvish"]}),
        )
        .await;
        assert_eq!(map["code"], "error", "{map}");
        let error = map["error"].as_str().unwrap();
        assert!(error.contains("klingon"), "{error}");
        assert!(error.len() <= capabilities_core::MAX_ERROR_BYTES, "{error}");
        for name in CODE_LANGUAGES {
            assert!(error.contains(name), "`{name}` missing: {error}");
        }

        // A known name beside an unknown one: the unknown one is dropped.
        let map = call_on_own_source(
            "repo_map",
            serde_json::json!({"languages": ["klingon", "rs"]}),
        )
        .await;
        assert_ne!(map["code"], "error", "{map}");
        assert!(
            map["data"]["map"].as_str().unwrap().contains("lib.rs"),
            "{map}"
        );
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
