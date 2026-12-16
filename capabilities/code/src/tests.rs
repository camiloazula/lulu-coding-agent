//! The code capability's tools, instructions and calls on its own source.

use super::*;
use std::collections::BTreeSet;
use std::sync::Mutex;

use capabilities_core::{
    AstSearchRequest, CapabilityContext, CapabilityResources, CodeIntelligence,
    DetectLanguagesRequest, RecoverPoisonedLock, RepoMapRequest, ToolIdentity, WorkflowStep,
    AST_SEARCH_DEFAULT_LIMIT, AST_SEARCH_MAX_LIMIT, CODE_LANGUAGES,
};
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
    let names: Vec<&str> = tools.iter().map(|tool| tool.def.name.as_str()).collect();
    assert_eq!(names, ["repo_map", "ast_search", "detect_languages"]);
    // All code-intel tools are read_only (no mutation → no approval prompt).
    assert!(
        tools.iter().all(|tool| tool.read_only),
        "code tools are read_only"
    );
    // Only repo_map carries its schema every request; detect_languages
    // (nothing to guess, languages already in the workspace context) and
    // the specialist ast_search are named in the note and loaded on call.
    for tool in &tools {
        let expect_deferred = tool.def.name != "repo_map";
        assert_eq!(
            tool.def.deferred, expect_deferred,
            "{} deferred should be {expect_deferred}",
            tool.def.name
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

#[async_trait::async_trait]
impl CodeIntelligence for RecordingBackend {
    async fn repo_map(
        &self,
        request: RepoMapRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        *self.repo_map_request.lock().recover_poisoned() = Some(request);
        Ok(serde_json::json!({"backend": "recording"}))
    }

    async fn detect_languages(
        &self,
        _request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in code adapter test".into())
    }

    async fn ast_search(
        &self,
        _request: AstSearchRequest,
    ) -> Result<serde_json::Value, model::ToolFault> {
        Err("unused in code adapter test".into())
    }
}

#[tokio::test]
async fn repo_map_delegates_to_the_bound_io_service() {
    let backend = Arc::new(RecordingBackend {
        repo_map_request: Mutex::new(None),
    });
    let capability = CodeCapability::default();
    capability.bind_resources(&CapabilityResources::new(Some(backend.clone())));
    let tool = capability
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
        .recover_poisoned()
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
        "List the workspace's public symbols (functions, classes, types) by file, each with its line. A large workspace comes back as directories with counts and some file names: call again with `path` set to one directory."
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
    let capability = CodeCapability::default();
    capability.bind_resources(&CapabilityResources::new(Some(io)));
    let tool = capability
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
        .expect_err("an unbound capability cannot inspect a workspace")
        .to_string();

    assert!(error.contains("no active I/O backend"));
}
