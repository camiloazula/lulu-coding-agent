//! `capability-web-search-exa` — Exa-backed web search.
//!
//! A `Slot("web-search")` backend, mutually exclusive with the other web-search
//! capabilities (`web-search-ddg`, `web-search-tavily`, `web-search-langsearch`):
//! the user picks ONE in `/websearch`, and every backend exposes the same
//! `web_search` tool so the switch is a drop-in replacement for the model. The
//! shared tool contract and HTTP/key plumbing live in [`web_search_core`].
//!
//! Exa (<https://exa.ai>) is an embeddings-based search API. Unlike the DDG
//! scraper it is keyed and rate-limit friendly, so there is no FIFO pacing
//! queue: requests go straight out. Highlights are requested with each search
//! so results carry a snippet, mirroring the DDG payload shape.
//!
//! The API key comes from `capabilities.web-search-exa.configurations.api_key`
//! in the global config, or the `EXA_API_KEY` environment variable.

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{advertise_result_range, WebSearchArgs};
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, CapabilitySetting, RequestEdit, ToolResponse,
};
use model::Tool;
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs, ToolResult};
use web_search_core::{
    max_results_setting, post_json, ApiKeySlot, Auth, ResultLimitSlot, API_KEY_SETTING,
    CONFIG_API_KEY, CONFIG_MAX_RESULTS, DEFAULT_RESULTS,
};

const CAPABILITY_NAME: &str = "web-search-exa";
const ENV_API_KEY: &str = "EXA_API_KEY";
const SEARCH_URL: &str = "https://api.exa.ai/search";
const FIND_SIMILAR_URL: &str = "https://api.exa.ai/findSimilar";

/// Exa accepts 1..=100 `numResults`.
const MAX_RESULTS: u64 = 100;

/// The tools whose `max_results` is bounded by [`MAX_RESULTS`].
const RESULT_TOOLS: &[&str] = &["web_search", "find_similar"];

const SETTINGS: &[CapabilitySetting] = &[API_KEY_SETTING, max_results_setting(MAX_RESULTS)];

/// A single search result in the shared web-search payload shape (`title` /
/// `snippet` / `url`, same as the DDG backend) plus Exa-specific extras.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "A single search result in the shared web-search payload shape (`title` /\n\
                   `snippet` / `url`, same as the DDG backend) plus Exa-specific extras."
)]
pub struct WebSearchResult {
    #[field(description = "The result's title.")]
    pub title: String,
    #[field(description = "Joined Exa highlights — the most relevant snippets of the page.")]
    pub snippet: String,
    #[field(description = "The result's URL.")]
    pub url: String,
    #[field(description = "The page's published date, when Exa reports one.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub published_date: String,
    #[field(description = "The page's author, when Exa reports one.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
}

/// Typed payload for the `web_search` tool. Unlike the DDG scraper there is no
/// `note` field: Exa is a real API, so a 200 with zero results is a genuine
/// empty result set, and transport/API failures surface as error envelopes.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `web_search` tool. Unlike the DDG scraper there is no\n\
                   `note` field: Exa is a real API, so a 200 with zero results is a genuine\n\
                   empty result set, and transport/API failures surface as error envelopes."
)]
pub struct WebSearchData {
    #[field(description = "The query that was searched.")]
    pub query: String,
    #[field(description = "The search results.")]
    pub results: Vec<WebSearchResult>,
}

/// Typed payload for the `find_similar` tool — same result shape, keyed by the
/// source URL instead of a query.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `find_similar` tool — same result shape, keyed by the\n\
                   source URL instead of a query."
)]
pub struct FindSimilarData {
    #[field(description = "The source URL the results are similar to.")]
    pub url: String,
    #[field(description = "The similar pages found.")]
    pub results: Vec<WebSearchResult>,
}

// ── Wire types ──────────────────────────────────────────────────────────

/// Exa `/search` request body (`camelCase` on the wire).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExaSearchRequest<'a> {
    query: &'a str,
    /// `auto` lets Exa pick between neural and keyword search per query.
    r#type: &'a str,
    num_results: u64,
    contents: ExaContentsSpec,
}

/// Exa `/findSimilar` request body.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExaFindSimilarRequest<'a> {
    url: &'a str,
    num_results: u64,
    contents: ExaContentsSpec,
}

/// Ask for highlights so every result carries snippet text.
#[derive(Debug, Serialize)]
struct ExaContentsSpec {
    highlights: bool,
}

/// The subset of an Exa response we read. Optional fields deserialize through
/// `Option` (not bare `#[serde(default)]`) so an explicit JSON `null` from the
/// API can never fail deserialization.
#[derive(Debug, Deserialize)]
struct ExaResponse {
    #[serde(default)]
    results: Vec<ExaResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExaResult {
    #[serde(default)]
    title: Option<String>,
    url: String,
    #[serde(default)]
    published_date: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    highlights: Vec<String>,
}

impl ExaResult {
    fn into_result(self) -> WebSearchResult {
        WebSearchResult {
            title: self.title.unwrap_or_default().trim().to_string(),
            snippet: self.highlights.join(" … ").trim().to_string(),
            url: self.url,
            published_date: self.published_date.unwrap_or_default(),
            author: self.author.unwrap_or_default(),
        }
    }
}

// ── Capability ──────────────────────────────────────────────────────────

#[derive(Clone, Default)]
pub struct WebSearchExaCapability {
    /// Seeded by `configure` from the merged runtime config; the `EXA_API_KEY`
    /// env fallback is resolved per call.
    api_key: ApiKeySlot,
    result_limit: ResultLimitSlot,
}

#[async_trait]
impl Capability for WebSearchExaCapability {
    fn name(&self) -> &'static str {
        CAPABILITY_NAME
    }
    fn kind(&self) -> CapabilityKind {
        // One web-search backend per session — `web-search-ddg`, `-tavily` and
        // `-langsearch` are the sibling `Slot("web-search")` picks in /capabilities.
        CapabilityKind::Slot("web-search")
    }
    fn description(&self) -> &'static str {
        "Exa web search"
    }

    fn display_name(&self) -> &'static str {
        "Exa"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Web
    }

    fn configure(&self, cfg: &config::Config) {
        self.api_key
            .seed_from_config(cfg, CAPABILITY_NAME, CONFIG_API_KEY);
        self.result_limit
            .seed_from_config(cfg, CAPABILITY_NAME, CONFIG_MAX_RESULTS);
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        SETTINGS
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        let mut tools = vec![self.web_search_tool(), self.find_similar_tool()];
        // `configure` runs after this, so the configured default is not known
        // yet: `before_request` publishes it on every request.
        for tool in &mut tools {
            advertise_result_range(&mut tool.def, MAX_RESULTS, Some(DEFAULT_RESULTS));
            // One line of the tool-search note names both.
            tool.def.group = Some("search the web with Exa");
        }
        tools
    }

    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        self.result_limit
            .advertise(edit.tool_defs, RESULT_TOOLS, MAX_RESULTS);
    }
}

/// Arguments for the `find_similar` tool.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(crate) struct FindSimilarArgs {
    #[field(description = "Absolute URL to find pages semantically similar to.")]
    url: String,
    #[field(
        description = "Results to return, within the schema's range; a count outside it is an error."
    )]
    max_results: Option<u64>,
}

impl WebSearchExaCapability {
    #[tool(
        name = "web_search",
        canonical,
        description = "Search the web for information using Exa",
        read_only,
        external_content,
        deferred
    )]
    #[tracing::instrument(
        name = "web_search.exa",
        skip_all,
        fields(
            web_search.query = %args.query,
            web_search.max_results = tracing::field::Empty,
            web_search.result_count = tracing::field::Empty,
        )
    )]
    async fn web_search(&self, args: WebSearchArgs) -> Result<ToolResponse<WebSearchData>, String> {
        let max_results = match self.result_limit.resolve(args.max_results, MAX_RESULTS) {
            Ok(count) => count,
            Err(e) => return Ok(ToolResponse::error("web_search failed", e)),
        };
        let api_key = match self
            .api_key
            .resolve(CAPABILITY_NAME, CONFIG_API_KEY, ENV_API_KEY)
        {
            Ok(k) => k,
            Err(e) => return Ok(ToolResponse::error("web_search failed", e)),
        };
        tracing::Span::current().record("web_search.max_results", max_results);
        let body = ExaSearchRequest {
            query: &args.query,
            r#type: "auto",
            num_results: max_results,
            contents: ExaContentsSpec { highlights: true },
        };
        let parsed: ExaResponse =
            match post_json("Exa", SEARCH_URL, Auth::XApiKey(&api_key), &body).await {
                Ok(p) => p,
                Err(e) => return Ok(ToolResponse::error("web_search failed", e)),
            };
        let data = WebSearchData {
            query: args.query,
            results: parsed
                .results
                .into_iter()
                .map(ExaResult::into_result)
                .collect(),
        };
        tracing::Span::current().record("web_search.result_count", data.results.len());
        let summary = format!(
            "Exa: {} result(s) for \"{}\"",
            data.results.len(),
            data.query
        );
        Ok(ToolResponse::ok(summary, data))
    }

    #[tool(
        name = "find_similar",
        guards(address = "url"),
        verb = "Find",
        target = "pages like {url}",
        description = "Find web pages semantically similar to a given URL (Exa). Use this to discover competitors, related articles, or alternative sources when you already have one good page.",
        read_only,
        external_content,
        deferred
    )]
    #[tracing::instrument(
        name = "find_similar.exa",
        skip_all,
        fields(find_similar.url = %args.url)
    )]
    async fn find_similar(
        &self,
        args: FindSimilarArgs,
    ) -> Result<ToolResponse<FindSimilarData>, String> {
        let max_results = match self.result_limit.resolve(args.max_results, MAX_RESULTS) {
            Ok(count) => count,
            Err(e) => return Ok(ToolResponse::error("find_similar failed", e)),
        };
        let api_key = match self
            .api_key
            .resolve(CAPABILITY_NAME, CONFIG_API_KEY, ENV_API_KEY)
        {
            Ok(k) => k,
            Err(e) => return Ok(ToolResponse::error("find_similar failed", e)),
        };
        let body = ExaFindSimilarRequest {
            url: &args.url,
            num_results: max_results,
            contents: ExaContentsSpec { highlights: true },
        };
        let parsed: ExaResponse =
            match post_json("Exa", FIND_SIMILAR_URL, Auth::XApiKey(&api_key), &body).await {
                Ok(p) => p,
                Err(e) => return Ok(ToolResponse::error("find_similar failed", e)),
            };
        let data = FindSimilarData {
            url: args.url,
            results: parsed
                .results
                .into_iter()
                .map(ExaResult::into_result)
                .collect(),
        };
        let summary = format!(
            "Exa: {} similar page(s) to {}",
            data.results.len(),
            data.url
        );
        Ok(ToolResponse::ok(summary, data))
    }
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(WebSearchExaCapability::default())
}

#[cfg(test)]
mod golden_schemas;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&WebSearchExaCapability::default().tools()).unwrap();
        capabilities_core::check_tool_display(&WebSearchExaCapability::default().tools()).unwrap();
    }

    /// The permission gate reads the address `find_similar` sends to Exa
    /// through the URL guard (#629): the tool declares that the guard reads
    /// its `url`.
    #[test]
    fn find_similar_declares_its_url_for_the_url_guard() {
        let tools = WebSearchExaCapability::default().tools();
        let similar = tools
            .iter()
            .find(|t| t.def.name == "find_similar")
            .expect("find_similar is registered");
        assert_eq!(similar.def.guarded, [model::GuardedArg::address("url")]);
        assert!(
            similar.read_only,
            "the guard runs before the read-only shortcut"
        );
        assert!(
            similar.def.parameters["properties"]
                .get(capabilities_core::URL_ARG)
                .is_some(),
            "{}",
            similar.def.parameters
        );
    }

    #[test]
    fn request_body_uses_exa_wire_casing() {
        let body = ExaSearchRequest {
            query: "rust async",
            r#type: "auto",
            num_results: 5,
            contents: ExaContentsSpec { highlights: true },
        };
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["query"], "rust async");
        assert_eq!(json["type"], "auto");
        assert_eq!(json["numResults"], 5, "camelCase on the wire");
        assert_eq!(json["contents"]["highlights"], true);
    }

    #[test]
    fn parses_real_response_shape_including_null_title() {
        // Representative /search response: camelCase fields, a null title, and
        // highlights (requested via contents.highlights).
        let json = r#"{
            "requestId": "req_123",
            "results": [
                {
                    "title": "Rust async book",
                    "url": "https://rust-lang.github.io/async-book/",
                    "publishedDate": "2025-01-01T00:00:00.000Z",
                    "author": "Rust Team",
                    "highlights": ["Async programming in Rust", "Futures and executors"]
                },
                {
                    "title": null,
                    "url": "https://example.com/untitled",
                    "highlights": []
                }
            ]
        }"#;
        let parsed: ExaResponse = serde_json::from_str(json).unwrap();
        let results: Vec<WebSearchResult> = parsed
            .results
            .into_iter()
            .map(ExaResult::into_result)
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Rust async book");
        assert_eq!(
            results[0].snippet,
            "Async programming in Rust … Futures and executors"
        );
        assert_eq!(results[0].published_date, "2025-01-01T00:00:00.000Z");
        assert_eq!(results[1].title, "", "null title maps to empty");
        assert!(results[1].snippet.is_empty());
    }

    #[test]
    fn configure_seeds_key_from_capability_config() {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_API_KEY, "exa-test-key");
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "14");
        let cap = WebSearchExaCapability::default();
        cap.configure(&cfg);
        assert_eq!(
            cap.api_key
                .resolve(CAPABILITY_NAME, CONFIG_API_KEY, ENV_API_KEY)
                .unwrap(),
            "exa-test-key"
        );
        assert_eq!(cap.result_limit.configured(), Some(14));

        // Re-configuring with an empty key clears it again (live config edit).
        cap.configure(&config::Config::default());
        assert!(!cap.api_key.is_seeded());
        assert_eq!(cap.result_limit.configured(), None);
    }

    fn max_results_properties(defs: &[model::ToolDef]) -> Vec<(String, serde_json::Value)> {
        RESULT_TOOLS
            .iter()
            .map(|name| {
                let def = defs.iter().find(|def| def.name == *name).unwrap();
                (
                    (*name).to_string(),
                    def.parameters["properties"]["max_results"].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn both_tool_schemas_publish_the_range_and_default() {
        let defs: Vec<_> = WebSearchExaCapability::default()
            .tools()
            .into_iter()
            .map(|tool| tool.def)
            .collect();
        for (name, property) in max_results_properties(&defs) {
            assert_eq!(property["minimum"], 1, "{name}");
            assert_eq!(property["maximum"], 100, "{name}");
            assert_eq!(property["default"], 10, "{name}");
            assert_eq!(
                property["description"],
                "Results to return, within the schema's range; a count outside it is an error.",
                "{name}"
            );
        }
    }

    #[test]
    fn the_setting_is_capped_at_the_backends_limit() {
        let cap = WebSearchExaCapability::default();
        let setting = cap.settings()[1];
        assert_eq!(setting.key(), CONFIG_MAX_RESULTS);
        assert_eq!(setting.max(), Some(MAX_RESULTS));
        assert_eq!(
            setting.normalize_input("101").unwrap_err().to_string(),
            "must be between 1 and 100"
        );
    }

    #[tokio::test]
    async fn each_request_advertises_the_configured_default() {
        let cap = WebSearchExaCapability::default();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "14");
        cap.configure(&cfg);

        let mut defs: Vec<_> = cap.tools().into_iter().map(|tool| tool.def).collect();
        let (mut messages, mut suffix) = (Vec::new(), String::new());
        cap.before_request(
            &CapabilityContext::detached(),
            &mut RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut defs,
            },
        )
        .await;

        for (name, property) in max_results_properties(&defs) {
            assert_eq!(property["default"], 14, "{name}");
            assert_eq!(property["maximum"], 100, "{name}");
        }
    }

    #[tokio::test]
    async fn a_count_outside_the_range_is_a_tool_error_before_any_request() {
        let cap = WebSearchExaCapability::default();
        for bad in [0, MAX_RESULTS + 1] {
            let expected = format!("max_results must be between 1 and 100 (got {bad})");
            let search = cap
                .web_search(WebSearchArgs {
                    query: "rust".into(),
                    max_results: Some(bad),
                })
                .await
                .unwrap();
            assert_eq!(search.error.as_deref(), Some(expected.as_str()));
            let similar = cap
                .find_similar(FindSimilarArgs {
                    url: "https://example.com".into(),
                    max_results: Some(bad),
                })
                .await
                .unwrap();
            assert_eq!(similar.error.as_deref(), Some(expected.as_str()));
        }
    }
}
