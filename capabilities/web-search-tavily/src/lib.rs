//! `capability-web-search-tavily` — Tavily-backed web search.
//!
//! A `Slot("web-search")` backend, mutually exclusive with the other web-search
//! capabilities (`web-search-ddg`, `web-search-exa`, `web-search-langsearch`):
//! the user picks ONE in `/websearch`, and every backend exposes the same
//! `web_search` tool so the switch is a drop-in replacement for the model. The
//! shared tool contract and HTTP/key plumbing live in [`web_search_core`].
//!
//! Tavily (<https://tavily.com>) is a search API built for LLM agents: results
//! come back as clean `title` / `url` / `content` triples with a relevance
//! score, so they map directly onto the shared payload shape with no scraping
//! or pacing queue.
//!
//! The API key comes from
//! `capabilities.web-search-tavily.configurations.api_key` in the global
//! config, or the `TAVILY_API_KEY` environment variable.

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{advertise_result_range, WebSearchArgs};
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, CapabilitySetting, RequestEdit, ToolResponse,
};
use model::Tool;
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolResult};
use web_search_core::{
    max_results_setting, post_json, ApiKeySlot, Auth, ResultLimitSlot, API_KEY_SETTING,
    CONFIG_API_KEY, CONFIG_MAX_RESULTS, DEFAULT_RESULTS,
};

const CAPABILITY_NAME: &str = "web-search-tavily";
const ENV_API_KEY: &str = "TAVILY_API_KEY";
const SEARCH_URL: &str = "https://api.tavily.com/search";

/// Tavily accepts up to 20 `max_results`.
const MAX_RESULTS: u64 = 20;

/// The tools whose `max_results` is bounded by [`MAX_RESULTS`].
const RESULT_TOOLS: &[&str] = &["web_search"];

const SETTINGS: &[CapabilitySetting] = &[API_KEY_SETTING, max_results_setting(MAX_RESULTS)];

/// A single search result in the shared web-search payload shape (`title` /
/// `snippet` / `url`, same as the DDG backend) plus Tavily's relevance score.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "A single search result in the shared web-search payload shape (`title` /\n\
                   `snippet` / `url`, same as the DDG backend) plus Tavily's relevance score."
)]
pub struct WebSearchResult {
    #[field(description = "The result's title.")]
    pub title: String,
    #[field(description = "Tavily's `content` — the most query-relevant excerpt of the page.")]
    pub snippet: String,
    #[field(description = "The result's URL.")]
    pub url: String,
    #[field(description = "Tavily relevance score in `0.0..=1.0` (higher is more relevant).")]
    pub score: f64,
}

/// Typed payload for the `web_search` tool. Unlike the DDG scraper there is no
/// `note` field: Tavily is a real API, so a 200 with zero results is a genuine
/// empty result set, and transport/API failures surface as error envelopes.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `web_search` tool. Unlike the DDG scraper there is no\n\
                   `note` field: Tavily is a real API, so a 200 with zero results is a genuine\n\
                   empty result set, and transport/API failures surface as error envelopes."
)]
pub struct WebSearchData {
    #[field(description = "The query that was searched.")]
    pub query: String,
    #[field(description = "The search results.")]
    pub results: Vec<WebSearchResult>,
}

// ── Wire types ──────────────────────────────────────────────────────────

/// Tavily `/search` request body (`snake_case` on the wire).
#[derive(Debug, Serialize)]
struct TavilySearchRequest<'a> {
    query: &'a str,
    max_results: u64,
    search_depth: &'a str,
}

/// The subset of a Tavily response we read. Optional fields deserialize
/// through `Option` (not bare `#[serde(default)]`): serde's `default` only
/// covers a MISSING field — an explicit JSON `null` would still fail to
/// deserialize into `String`/`f64`, and an external API's nulls must never
/// crash the tool.
#[derive(Debug, Deserialize)]
struct TavilyResponse {
    #[serde(default)]
    results: Vec<TavilyResult>,
}

#[derive(Debug, Deserialize)]
struct TavilyResult {
    #[serde(default)]
    title: Option<String>,
    url: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    score: Option<f64>,
}

impl TavilyResult {
    fn into_result(self) -> WebSearchResult {
        WebSearchResult {
            title: self.title.unwrap_or_default().trim().to_string(),
            snippet: self.content.unwrap_or_default().trim().to_string(),
            url: self.url,
            score: self.score.unwrap_or_default(),
        }
    }
}

// ── Capability ──────────────────────────────────────────────────────────

#[derive(Clone, Default)]
pub struct WebSearchTavilyCapability {
    /// Seeded by `configure` from the merged runtime config; the
    /// `TAVILY_API_KEY` env fallback is resolved per call.
    api_key: ApiKeySlot,
    result_limit: ResultLimitSlot,
}

#[async_trait]
impl Capability for WebSearchTavilyCapability {
    fn name(&self) -> &'static str {
        CAPABILITY_NAME
    }
    fn kind(&self) -> CapabilityKind {
        // One web-search backend per session — `web-search-ddg`, `-exa` and
        // `-langsearch` are the sibling `Slot("web-search")` picks in /capabilities.
        CapabilityKind::Slot("web-search")
    }
    fn description(&self) -> &'static str {
        "Tavily web search"
    }

    fn display_name(&self) -> &'static str {
        "Tavily"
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
        let mut tools = vec![self.web_search_tool()];
        // `configure` runs after this, so the configured default is not known
        // yet: `before_request` publishes it on every request.
        for tool in &mut tools {
            advertise_result_range(&mut tool.def, MAX_RESULTS, Some(DEFAULT_RESULTS));
        }
        tools
    }

    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        self.result_limit
            .advertise(edit.tool_defs, RESULT_TOOLS, MAX_RESULTS);
    }
}

impl WebSearchTavilyCapability {
    #[tool(
        name = "web_search",
        canonical,
        description = "Search the web for information using Tavily",
        read_only,
        external_content,
        deferred
    )]
    #[tracing::instrument(
        name = "web_search.tavily",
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
        let body = TavilySearchRequest {
            query: &args.query,
            max_results,
            search_depth: "basic",
        };
        let parsed: TavilyResponse =
            match post_json("Tavily", SEARCH_URL, Auth::Bearer(&api_key), &body).await {
                Ok(p) => p,
                Err(e) => return Ok(ToolResponse::error("web_search failed", e)),
            };
        let data = WebSearchData {
            query: args.query,
            results: parsed
                .results
                .into_iter()
                .map(TavilyResult::into_result)
                .collect(),
        };
        tracing::Span::current().record("web_search.result_count", data.results.len());
        let summary = format!(
            "Tavily: {} result(s) for \"{}\"",
            data.results.len(),
            data.query
        );
        Ok(ToolResponse::ok(summary, data))
    }
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(WebSearchTavilyCapability::default())
}

#[cfg(test)]
mod golden_schemas;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&WebSearchTavilyCapability::default().tools())
            .unwrap();
        capabilities_core::check_tool_display(&WebSearchTavilyCapability::default().tools())
            .unwrap();
    }

    #[test]
    fn request_body_uses_tavily_wire_casing() {
        let body = TavilySearchRequest {
            query: "rust async",
            max_results: 5,
            search_depth: "basic",
        };
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["query"], "rust async");
        assert_eq!(json["max_results"], 5, "snake_case on the wire");
        assert_eq!(json["search_depth"], "basic");
    }

    #[test]
    fn parses_real_response_shape() {
        // Representative /search response: snake_case fields, results carrying
        // title/url/content/score, plus extra fields we ignore.
        let json = r#"{
            "query": "rust async",
            "answer": null,
            "results": [
                {
                    "title": "Async Rust",
                    "url": "https://rust-lang.github.io/async-book/",
                    "content": "Asynchronous programming in Rust with futures.",
                    "score": 0.91,
                    "raw_content": null
                },
                {
                    "title": null,
                    "url": "https://example.com/untitled",
                    "content": null,
                    "score": null
                }
            ],
            "response_time": 1.03,
            "request_id": "req_abc"
        }"#;
        let parsed: TavilyResponse = serde_json::from_str(json).unwrap();
        let results: Vec<WebSearchResult> = parsed
            .results
            .into_iter()
            .map(TavilyResult::into_result)
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Async Rust");
        assert_eq!(
            results[0].snippet,
            "Asynchronous programming in Rust with futures."
        );
        assert!((results[0].score - 0.91).abs() < f64::EPSILON);
        // Explicit JSON nulls (not just missing fields) must map to defaults,
        // never fail deserialization.
        assert!(results[1].title.is_empty());
        assert!(results[1].snippet.is_empty());
        assert!(results[1].score.abs() < f64::EPSILON);
    }

    #[test]
    fn configure_seeds_key_from_capability_config() {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_API_KEY, "tvly-test-key");
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "11");
        let cap = WebSearchTavilyCapability::default();
        cap.configure(&cfg);
        assert_eq!(
            cap.api_key
                .resolve(CAPABILITY_NAME, CONFIG_API_KEY, ENV_API_KEY)
                .unwrap(),
            "tvly-test-key"
        );
        assert_eq!(cap.result_limit.configured(), Some(11));

        // Re-configuring with an empty key clears it again (live config edit).
        cap.configure(&config::Config::default());
        assert!(!cap.api_key.is_seeded());
        assert_eq!(cap.result_limit.configured(), None);
    }

    fn max_results_property(defs: &[model::ToolDef]) -> serde_json::Value {
        let def = defs.iter().find(|def| def.name == "web_search").unwrap();
        def.parameters["properties"]["max_results"].clone()
    }

    #[test]
    fn the_tool_schema_publishes_the_range_and_default() {
        let defs: Vec<_> = WebSearchTavilyCapability::default()
            .tools()
            .into_iter()
            .map(|tool| tool.def)
            .collect();
        let property = max_results_property(&defs);
        assert_eq!(property["minimum"], 1);
        assert_eq!(property["maximum"], 20);
        assert_eq!(property["default"], 10);
        assert_eq!(
            property["description"],
            "Results to return, within the schema's range; a count outside it is an error."
        );
    }

    #[test]
    fn the_setting_is_capped_at_the_backends_limit() {
        let cap = WebSearchTavilyCapability::default();
        let setting = cap.settings()[1];
        assert_eq!(setting.key(), CONFIG_MAX_RESULTS);
        assert_eq!(setting.max(), Some(MAX_RESULTS));
        assert_eq!(
            setting.normalize_input("21").unwrap_err().to_string(),
            "must be between 1 and 20"
        );
    }

    #[tokio::test]
    async fn each_request_advertises_the_configured_default() {
        let cap = WebSearchTavilyCapability::default();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "11");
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

        let property = max_results_property(&defs);
        assert_eq!(property["default"], 11);
        assert_eq!(property["maximum"], 20);
    }

    #[tokio::test]
    async fn a_count_outside_the_range_is_a_tool_error_before_any_request() {
        let cap = WebSearchTavilyCapability::default();
        for bad in [0, MAX_RESULTS + 1] {
            let response = cap
                .web_search(WebSearchArgs {
                    query: "rust".into(),
                    max_results: Some(bad),
                })
                .await
                .unwrap();
            let expected = format!("max_results must be between 1 and 20 (got {bad})");
            assert_eq!(response.error.as_deref(), Some(expected.as_str()));
        }
    }
}
