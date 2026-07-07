use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use model::Tool;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::tool;
use web_search_core::{ResultLimitSlot, CONFIG_MAX_RESULTS};

use super::client::{build_client, read_body_capped};
use super::instant::{map_instant, DdgInstant};
use super::queue::enqueue_search;
use super::{InstantAnswerData, InstantAnswerKind, WebSearchData, CAPABILITY_NAME, MAX_RESULTS};

#[derive(Clone, Default)]
pub struct WebSearchDdgCapability {
    pub(super) result_limit: ResultLimitSlot,
}

#[async_trait]
impl Capability for WebSearchDdgCapability {
    fn name(&self) -> &'static str {
        CAPABILITY_NAME
    }
    fn kind(&self) -> capabilities_core::CapabilityKind {
        // One web-search backend per session — a future `capability-exa` etc.
        // would also be `Slot("web-search")` and the user picks one in
        // /capabilities.
        capabilities_core::CapabilityKind::Slot("web-search")
    }
    fn description(&self) -> &'static str {
        "DuckDuckGo web search."
    }

    fn configure(&self, cfg: &config::Config) {
        self.result_limit
            .seed_from_config(cfg, CAPABILITY_NAME, CONFIG_MAX_RESULTS);
    }

    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            CONFIG_MAX_RESULTS.to_string(),
            serde_json::Value::String(String::new()),
        );
        m
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.web_search_tool(), self.instant_answer_tool()]
    }
}

/// Arguments for the `web_search` tool.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct WebSearchArgs {
    /// Search query.
    query: String,
    /// Max results (default 10, unless `DuckDuckGo` has a configured result limit).
    max_results: Option<u64>,
}

/// Arguments for the `instant_answer` tool.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct InstantAnswerArgs {
    /// The term or question to look up, e.g. "what is rust", "define machine
    /// learning", "150 usd to eur", "capital of Peru".
    query: String,
}

impl WebSearchDdgCapability {
    #[tool(
        name = "web_search",
        description = "Search the web for information using DuckDuckGo",
        read_only,
        deferred
    )]
    #[tracing::instrument(
        name = "web_search.duckduckgo",
        skip_all,
        fields(
            web_search.query = %args.query,
            web_search.max_results = tracing::field::Empty,
            web_search.result_count = tracing::field::Empty,
        )
    )]
    async fn web_search(&self, args: WebSearchArgs) -> Result<ToolResponse<WebSearchData>, String> {
        let query = args.query;
        let max_results = self.result_limit.resolve(args.max_results, MAX_RESULTS);
        tracing::Span::current().record("web_search.max_results", max_results);

        // Funnel every search through the global FIFO worker: it serializes DDG
        // requests and spaces them by at least `MIN_REQUEST_INTERVAL`, so a burst
        // of agent searches can never trip DDG's rate-based anomaly block. The
        // span time therefore includes any queue wait.
        let result = enqueue_search(query, max_results as usize).await;
        if let Ok(resp) = &result {
            let n = resp.data.as_ref().map_or(0, |d| d.results.len());
            tracing::Span::current().record("web_search.result_count", n);
        }
        result
    }

    #[tool(
        name = "instant_answer",
        description = "Get a direct, authoritative instant answer from DuckDuckGo for DEFINITIONAL, FACTUAL, or COMPUTATIONAL queries — e.g. 'what is X', 'define Y', unit/currency conversions, calculations, capitals, dates. Returns a clean encyclopedic abstract, dictionary definition, or direct answer with source, and never gets rate-limited. It does NOT search the open web: to find pages, people, companies, news, or anything not in a reference source, use `web_search` instead. When `kind` is `none` there was no instant answer — fall back to `web_search`.",
        read_only,
        deferred
    )]
    #[tracing::instrument(
        name = "instant_answer.duckduckgo",
        skip_all,
        fields(instant_answer.query = %args.query)
    )]
    async fn instant_answer(
        &self,
        args: InstantAnswerArgs,
    ) -> Result<ToolResponse<InstantAnswerData>, String> {
        let query = args.query;
        let fail = |detail: String| -> Result<ToolResponse<InstantAnswerData>, String> {
            Ok(ToolResponse::error("instant_answer failed", detail))
        };

        // The official JSON Instant Answer API — curated/encyclopedic answers
        // only, no open-web ranking, and not subject to the scrape anomaly
        // block, so it bypasses the FIFO queue entirely. `no_html` strips
        // markup, `skip_disambig` collapses "did you mean" pages, `t=` is the
        // app-name DDG asks clients to send.
        let client = match build_client() {
            Ok(c) => c,
            Err(e) => return fail(format!("instant_answer failed: {e}")),
        };
        let url = format!(
            "https://api.duckduckgo.com/?q={}&format=json&no_html=1&skip_disambig=1&t=lulu",
            urlencoding::encode(&query)
        );
        let resp = match client.get(&url).send().await {
            Ok(r) => r,
            Err(e) => return fail(format!("instant_answer failed: {e}")),
        };
        let body = match read_body_capped(resp).await {
            Ok(b) => b,
            Err(e) => return fail(format!("instant_answer failed: {e}")),
        };
        let raw: DdgInstant = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => return fail(format!("instant_answer failed: bad JSON: {e}")),
        };

        let data = map_instant(query, raw);
        let summary = match data.kind {
            InstantAnswerKind::None => {
                format!("no instant answer for \"{}\" — use web_search", data.query)
            }
            _ => format!("instant answer for \"{}\"", data.query),
        };
        Ok(ToolResponse::ok(summary, data))
    }
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(WebSearchDdgCapability::default())
}
