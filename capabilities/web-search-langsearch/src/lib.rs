//! `capability-web-search-langsearch` — `LangSearch`-backed web search.
//!
//! A `Slot("web-search")` backend, mutually exclusive with the other web-search
//! capabilities (`web-search-ddg`, `web-search-exa`, `web-search-tavily`): the
//! user picks ONE in `/websearch`, and every backend exposes the same
//! `web_search` tool so the switch is a drop-in replacement for the model. The
//! shared tool contract and HTTP/key plumbing live in [`web_search_core`].
//!
//! `LangSearch` (<https://langsearch.com>) is a web search API built for LLM
//! agents, included in its free plan. Results come back under
//! `data.webPages.value` as `name` / `url` / `snippet` / `datePublished`, so
//! they map directly onto the shared payload shape.
//!
//! The API key comes from
//! `capabilities.web-search-langsearch.configurations.api_key` in the global
//! config, or the `LANGSEARCH_API_KEY` environment variable.

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{advertise_result_range, WebSearchArgs};
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, CapabilitySetting, RequestEdit, ToolResponse,
};
use model::Tool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tool_macro::{tool, ToolResult};
use web_search_core::{
    max_results_setting, post_json, ApiError, ApiKeySlot, Auth, ResultLimitSlot, API_KEY_SETTING,
    CONFIG_API_KEY, CONFIG_MAX_RESULTS, DEFAULT_RESULTS,
};

const CAPABILITY_NAME: &str = "web-search-langsearch";
const ENV_API_KEY: &str = "LANGSEARCH_API_KEY";
const SEARCH_URL: &str = "https://api.langsearch.com/v1/web-search";

/// `LangSearch` rejects a `count` above 50.
const MAX_RESULTS: u64 = 50;

/// The `code` a successful `LangSearch` body carries.
const OK_CODE: u64 = 200;

/// The status, HTTP or body `code`, of a rate limit or a spent daily allowance.
const RATE_LIMITED: u16 = 429;

/// What a 429 that names the daily allowance means, said before the API's own
/// text: a tool error is cut at 400 characters, and the model must read that
/// waiting, not retrying, is the fix.
const ALLOWANCE_HINT: &str =
    "LangSearch daily allowance spent. It is shared by every key on the account \
     and resets at 00:00 UTC: web search will fail until then, so do not retry it.";

/// What any other 429 means: most likely a short-term rate limit, which the
/// guide tells apart from a spent allowance.
const RATE_LIMIT_HINT: &str =
    "LangSearch rate limit reached: wait a minute before the next search. If it \
     keeps failing, the daily allowance is spent and resets at 00:00 UTC.";

/// Words in a 429's text that say the daily allowance, not a rate, ran out.
const ALLOWANCE_WORDS: [&str; 4] = ["allowance", "quota", "daily", "exhausted"];

/// A 429 `error` led by what it means: the spent allowance when its text says
/// so, a short-term rate limit otherwise.
fn explain_rate_limit(error: &str) -> String {
    let text = error.to_lowercase();
    let hint = if ALLOWANCE_WORDS.iter().any(|word| text.contains(word)) {
        ALLOWANCE_HINT
    } else {
        RATE_LIMIT_HINT
    };
    format!("{hint} {error}")
}

/// The tool error for a failed request: an HTTP 429 is explained, the rest is
/// the shared message as it is.
fn describe_failure(error: ApiError) -> String {
    if error.status == Some(RATE_LIMITED) {
        explain_rate_limit(&error.message)
    } else {
        error.message
    }
}

/// The tools whose `max_results` is bounded by [`MAX_RESULTS`].
const RESULT_TOOLS: &[&str] = &["web_search"];

const SETTINGS: &[CapabilitySetting] = &[API_KEY_SETTING, max_results_setting(MAX_RESULTS)];

/// A single search result in the shared web-search payload shape (`title` /
/// `snippet` / `url`) plus the page's publication date when `LangSearch` knows it.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "A single search result in the shared web-search payload shape (`title` /\n\
                   `snippet` / `url`) plus the page's publication date when `LangSearch` knows it."
)]
pub struct WebSearchResult {
    #[field(description = "The result's title.")]
    pub title: String,
    #[field(description = "The result's snippet.")]
    pub snippet: String,
    #[field(description = "The result's URL.")]
    pub url: String,
    #[field(description = "`LangSearch`'s `datePublished`; empty when unknown.")]
    pub published_date: String,
}

/// Typed payload for the `web_search` tool. A 200 with zero results is a
/// genuine empty result set; transport, HTTP and body-level API failures
/// surface as error envelopes.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `web_search` tool. A 200 with zero results is a\n\
                   genuine empty result set; transport, HTTP and body-level API failures\n\
                   surface as error envelopes."
)]
pub struct WebSearchData {
    #[field(description = "The query that was searched.")]
    pub query: String,
    #[field(description = "The search results.")]
    pub results: Vec<WebSearchResult>,
}

// ── Wire types ──────────────────────────────────────────────────────────

/// `LangSearch` `/v1/web-search` request body. `freshness`, the domain filters
/// and `contents` are left out: the API's defaults (no time limit, no filter,
/// snippet mode) are what the shared contract asks for.
#[derive(Debug, Serialize)]
struct LangSearchRequest<'a> {
    query: &'a str,
    count: u64,
}

/// The subset of a `LangSearch` response we read. Optional fields deserialize
/// through `Option` (not bare `#[serde(default)]`): serde's `default` only
/// covers a MISSING field — an explicit JSON `null` would still fail to
/// deserialize into `String`, and an external API's nulls must never crash
/// the tool.
#[derive(Debug, Deserialize)]
struct LangSearchResponse {
    /// The body-level status: `200` on success, documented as either a
    /// number or a string.
    #[serde(default)]
    code: Option<Value>,
    /// The request's trace id, for `LangSearch` support.
    #[serde(default)]
    log_id: Option<String>,
    #[serde(default)]
    msg: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    data: Option<LangSearchData>,
}

#[derive(Debug, Deserialize)]
struct LangSearchData {
    #[serde(default, rename = "webPages")]
    web_pages: Option<LangSearchPages>,
}

#[derive(Debug, Deserialize)]
struct LangSearchPages {
    #[serde(default)]
    value: Option<Vec<LangSearchResult>>,
}

#[derive(Debug, Deserialize)]
struct LangSearchResult {
    #[serde(default)]
    name: Option<String>,
    url: String,
    #[serde(default)]
    snippet: Option<String>,
    #[serde(default, rename = "datePublished")]
    date_published: Option<String>,
}

impl LangSearchResult {
    fn into_result(self) -> WebSearchResult {
        WebSearchResult {
            title: self.name.unwrap_or_default().trim().to_string(),
            snippet: self.snippet.unwrap_or_default().trim().to_string(),
            url: self.url,
            published_date: self.date_published.unwrap_or_default(),
        }
    }
}

impl LangSearchResponse {
    /// The results of a successful body, or the API's own error when the
    /// body's `code` is not 200. `LangSearch` can answer an HTTP 2xx whose body
    /// reports a failure; reading that as "no results" would tell the model
    /// the web holds nothing on its query. A server error reported this way
    /// is not retried: `post_json` retries on the HTTP status, which the guide
    /// makes the primary check.
    fn into_results(self) -> Result<Vec<WebSearchResult>, String> {
        let ok = match &self.code {
            None => true,
            Some(Value::Number(n)) => n.as_u64() == Some(OK_CODE),
            Some(Value::String(s)) => s.trim() == OK_CODE.to_string(),
            Some(_) => false,
        };
        if !ok {
            let code = self.code.map_or_else(String::new, |c| match c {
                Value::String(s) => s,
                other => other.to_string(),
            });
            let reason = self
                .msg
                .or(self.message)
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "no message".to_string());
            let trace = self
                .log_id
                .filter(|id| !id.trim().is_empty())
                .map_or_else(String::new, |id| format!(", log_id {id}"));
            let error = format!("LangSearch API error (code {code}{trace}): {reason}");
            return Err(if code.trim() == RATE_LIMITED.to_string() {
                explain_rate_limit(&error)
            } else {
                error
            });
        }
        Ok(self
            .data
            .and_then(|data| data.web_pages)
            .and_then(|pages| pages.value)
            .unwrap_or_default()
            .into_iter()
            .map(LangSearchResult::into_result)
            .collect())
    }
}

// ── Capability ──────────────────────────────────────────────────────────

#[derive(Clone, Default)]
pub struct WebSearchLangSearchCapability {
    /// Seeded by `configure` from the merged runtime config; the
    /// `LANGSEARCH_API_KEY` env fallback is resolved per call.
    api_key: ApiKeySlot,
    result_limit: ResultLimitSlot,
}

#[async_trait]
impl Capability for WebSearchLangSearchCapability {
    fn name(&self) -> &'static str {
        CAPABILITY_NAME
    }
    fn kind(&self) -> CapabilityKind {
        // One web-search backend per session — `web-search-ddg`, `-exa` and
        // `-tavily` are the sibling `Slot("web-search")` picks in /websearch.
        CapabilityKind::Slot("web-search")
    }
    fn description(&self) -> &'static str {
        "LangSearch web search"
    }

    fn display_name(&self) -> &'static str {
        "LangSearch"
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

impl WebSearchLangSearchCapability {
    #[tool(
        name = "web_search",
        canonical,
        description = "Search the web for information using LangSearch",
        read_only,
        external_content,
        deferred
    )]
    #[tracing::instrument(
        name = "web_search.langsearch",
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
        let body = LangSearchRequest {
            query: &args.query,
            count: max_results,
        };
        let parsed: LangSearchResponse =
            match post_json("LangSearch", SEARCH_URL, Auth::Bearer(&api_key), &body).await {
                Ok(p) => p,
                Err(e) => {
                    return Ok(ToolResponse::error(
                        "web_search failed",
                        describe_failure(e),
                    ))
                }
            };
        let results = match parsed.into_results() {
            Ok(results) => results,
            Err(e) => return Ok(ToolResponse::error("web_search failed", e)),
        };
        let data = WebSearchData {
            query: args.query,
            results,
        };
        tracing::Span::current().record("web_search.result_count", data.results.len());
        let summary = format!(
            "LangSearch: {} result(s) for \"{}\"",
            data.results.len(),
            data.query
        );
        Ok(ToolResponse::ok(summary, data))
    }
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(WebSearchLangSearchCapability::default())
}

#[cfg(test)]
mod golden_schemas;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&WebSearchLangSearchCapability::default().tools())
            .unwrap();
        capabilities_core::check_tool_display(&WebSearchLangSearchCapability::default().tools())
            .unwrap();
    }

    #[test]
    fn request_body_carries_only_query_and_count() {
        let body = LangSearchRequest {
            query: "rust async",
            count: 5,
        };
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"query": "rust async", "count": 5}),
            "no freshness, filters or contents: the API's defaults apply"
        );
    }

    #[test]
    fn parses_real_response_shape() {
        // The documented /v1/web-search response: a body-level code, results
        // under data.webPages.value, plus fields we ignore.
        let json = r#"{
            "code": 200,
            "log_id": "abc123",
            "msg": null,
            "data": {
                "_type": "SearchResponse",
                "queryContext": {"originalQuery": "rust async"},
                "webPages": {
                    "webSearchUrl": null,
                    "someResultsRemoved": false,
                    "value": [
                        {
                            "id": "https://api.langsearch.com/v1/#WebPages.0",
                            "name": " Async Rust ",
                            "url": "https://rust-lang.github.io/async-book/",
                            "displayUrl": "rust-lang.github.io/async-book",
                            "snippet": "Asynchronous programming in Rust with futures.",
                            "datePublished": "2024-05-01T00:00:00Z"
                        },
                        {
                            "id": null,
                            "name": null,
                            "url": "https://example.com/untitled",
                            "displayUrl": null,
                            "snippet": null,
                            "datePublished": null
                        }
                    ]
                }
            },
            "usage": {"input_tokens": 2, "output_tokens": 12}
        }"#;
        let parsed: LangSearchResponse = serde_json::from_str(json).unwrap();
        let results = parsed.into_results().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Async Rust");
        assert_eq!(
            results[0].snippet,
            "Asynchronous programming in Rust with futures."
        );
        assert_eq!(results[0].published_date, "2024-05-01T00:00:00Z");
        // Explicit JSON nulls (not just missing fields) must map to defaults,
        // never fail deserialization.
        assert!(results[1].title.is_empty());
        assert!(results[1].snippet.is_empty());
        assert!(results[1].published_date.is_empty());
    }

    #[test]
    fn a_body_without_pages_is_an_empty_result_set() {
        for json in [
            r#"{"code": 200, "data": {"webPages": {"value": []}}}"#,
            r#"{"code": "200", "data": {"webPages": null}}"#,
            r#"{"data": null}"#,
        ] {
            let parsed: LangSearchResponse = serde_json::from_str(json).unwrap();
            assert!(parsed.into_results().unwrap().is_empty(), "{json}");
        }
    }

    #[test]
    fn a_result_without_a_url_is_unexpected_json_not_a_blank_link() {
        // `url` is the one field the API marks required, and a result the
        // model cannot cite is no result: the whole body is refused, as
        // Tavily and Exa refuse it.
        let json =
            r#"{"code": 200, "data": {"webPages": {"value": [{"name": "x", "url": null}]}}}"#;
        assert!(serde_json::from_str::<LangSearchResponse>(json).is_err());
    }

    #[test]
    fn a_body_code_other_than_200_is_an_error_not_an_empty_list() {
        let cases = [
            (
                r#"{"code": 500, "log_id": "x", "msg": "internal", "data": null}"#,
                "LangSearch API error (code 500, log_id x): internal",
            ),
            (
                r#"{"code": "401", "message": "invalid key"}"#,
                "LangSearch API error (code 401): invalid key",
            ),
            (
                r#"{"code": 500, "msg": "  ", "data": {"webPages": {"value": []}}}"#,
                "LangSearch API error (code 500): no message",
            ),
        ];
        for (json, expected) in cases {
            let parsed: LangSearchResponse = serde_json::from_str(json).unwrap();
            assert_eq!(parsed.into_results().unwrap_err(), expected, "{json}");
        }
    }

    #[test]
    fn a_429_says_what_ran_out_before_the_apis_own_text() {
        // By body code, naming the allowance.
        let json = r#"{"code": 429, "log_id": "abc", "msg": "daily allowance exceeded"}"#;
        let parsed: LangSearchResponse = serde_json::from_str(json).unwrap();
        let error = parsed.into_results().unwrap_err();
        assert!(error.starts_with(ALLOWANCE_HINT), "{error}");
        assert!(
            error.ends_with("(code 429, log_id abc): daily allowance exceeded"),
            "{error}"
        );
        // By HTTP status, naming nothing: a short-term rate limit.
        let error = describe_failure(ApiError {
            status: Some(429),
            message: "LangSearch API error (HTTP 429 Too Many Requests): {}".into(),
        });
        assert!(error.starts_with(RATE_LIMIT_HINT), "{error}");
        assert!(error.contains("HTTP 429"), "{error}");
        // A quota message by HTTP status is the allowance too.
        let error = describe_failure(ApiError {
            status: Some(429),
            message: "LangSearch API error (HTTP 429): token quota exhausted".into(),
        });
        assert!(error.starts_with(ALLOWANCE_HINT), "{error}");
        // Both hints survive the 400-character cut of a tool error.
        for hint in [ALLOWANCE_HINT, RATE_LIMIT_HINT] {
            assert!(hint.len() < 300, "{hint}");
            assert!(hint.contains("00:00 UTC"), "{hint}");
        }
    }

    #[test]
    fn any_other_failure_is_the_shared_message_as_it_is() {
        for status in [None, Some(401), Some(503)] {
            let message = "LangSearch API error (HTTP 401 Unauthorized): bad key";
            let error = describe_failure(ApiError {
                status,
                message: message.into(),
            });
            assert_eq!(error, message);
        }
    }

    #[test]
    fn configure_seeds_key_from_capability_config() {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_API_KEY, "sk-test-key");
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "30");
        let cap = WebSearchLangSearchCapability::default();
        cap.configure(&cfg);
        assert_eq!(
            cap.api_key
                .resolve(CAPABILITY_NAME, CONFIG_API_KEY, ENV_API_KEY)
                .unwrap(),
            "sk-test-key"
        );
        assert_eq!(cap.result_limit.configured(), Some(30));

        // Re-configuring with an empty key clears it again (live config edit).
        cap.configure(&config::Config::default());
        assert!(!cap.api_key.is_seeded());
        assert_eq!(cap.result_limit.configured(), None);
    }

    fn max_results_property(defs: &[model::ToolDef]) -> Value {
        let def = defs.iter().find(|def| def.name == "web_search").unwrap();
        def.parameters["properties"]["max_results"].clone()
    }

    #[test]
    fn the_tool_schema_publishes_the_range_and_default() {
        let defs: Vec<_> = WebSearchLangSearchCapability::default()
            .tools()
            .into_iter()
            .map(|tool| tool.def)
            .collect();
        let property = max_results_property(&defs);
        assert_eq!(property["minimum"], 1);
        assert_eq!(property["maximum"], 50);
        assert_eq!(property["default"], 10);
        assert_eq!(
            property["description"],
            "Results to return, within the schema's range; a count outside it is an error."
        );
    }

    #[test]
    fn the_setting_is_capped_at_the_backends_limit() {
        let cap = WebSearchLangSearchCapability::default();
        let setting = cap.settings()[1];
        assert_eq!(setting.key(), CONFIG_MAX_RESULTS);
        assert_eq!(setting.max(), Some(MAX_RESULTS));
        assert_eq!(
            setting.normalize_input("51").unwrap_err().to_string(),
            "must be between 1 and 50"
        );
    }

    #[tokio::test]
    async fn each_request_advertises_the_configured_default() {
        let cap = WebSearchLangSearchCapability::default();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "30");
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
        assert_eq!(property["default"], 30);
        assert_eq!(property["maximum"], 50);
    }

    #[tokio::test]
    async fn a_count_outside_the_range_is_a_tool_error_before_any_request() {
        let cap = WebSearchLangSearchCapability::default();
        for bad in [0, MAX_RESULTS + 1] {
            let response = cap
                .web_search(WebSearchArgs {
                    query: "rust".into(),
                    max_results: Some(bad),
                })
                .await
                .unwrap();
            let expected = format!("max_results must be between 1 and 50 (got {bad})");
            assert_eq!(response.error.as_deref(), Some(expected.as_str()));
        }
    }
}
