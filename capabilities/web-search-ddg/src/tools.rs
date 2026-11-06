use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, CapabilitySetting, RequestEdit, ToolResponse,
};
use model::Tool;
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs};
use web_search_core::{
    advertise_result_range, max_results_setting, ResultLimitSlot, WebSearchArgs,
    CONFIG_MAX_RESULTS, DEFAULT_RESULTS,
};

use super::client::{build_client, read_body_capped};
use super::instant::{map_instant, DdgInstant};
use super::queue::enqueue_search;
use super::{InstantAnswerData, InstantAnswerKind, WebSearchData, CAPABILITY_NAME, MAX_RESULTS};

/// The tools whose `max_results` is bounded by [`MAX_RESULTS`].
const RESULT_TOOLS: &[&str] = &["web_search"];

const SETTINGS: &[CapabilitySetting] = &[max_results_setting(MAX_RESULTS)];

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
        "DuckDuckGo web search"
    }

    fn display_name(&self) -> &'static str {
        "DuckDuckGo"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Web
    }

    fn configure(&self, cfg: &config::Config) {
        self.result_limit
            .seed_from_config(cfg, CAPABILITY_NAME, CONFIG_MAX_RESULTS);
    }

    fn settings(&self) -> &'static [CapabilitySetting] {
        SETTINGS
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        let mut search = self.web_search_tool();
        // `configure` runs after this, so the configured default is not known
        // yet: `before_request` publishes it on every request.
        advertise_result_range(&mut search.def, MAX_RESULTS, Some(DEFAULT_RESULTS));
        let mut tools = vec![search, self.instant_answer_tool()];
        // One line of the tool-search note names both.
        for tool in &mut tools {
            tool.def.group = Some("search the web with DuckDuckGo");
        }
        tools
    }

    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        self.result_limit
            .advertise(edit.tool_defs, RESULT_TOOLS, MAX_RESULTS);
    }
}

/// Arguments for the `instant_answer` tool.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(crate) struct InstantAnswerArgs {
    #[field(
        description = "The term or question to look up, e.g. \"what is rust\", \"define machine\n\
                       learning\", \"150 usd to eur\", \"capital of Peru\"."
    )]
    query: String,
}

impl WebSearchDdgCapability {
    #[tool(
        name = "web_search",
        canonical,
        description = "Search the web for information using DuckDuckGo",
        read_only,
        external_content,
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
    pub(super) async fn web_search(
        &self,
        args: WebSearchArgs,
    ) -> Result<ToolResponse<WebSearchData>, String> {
        let query = args.query;
        let max_results = match self.result_limit.resolve(args.max_results, MAX_RESULTS) {
            Ok(count) => count,
            Err(e) => return Ok(ToolResponse::error("web_search failed", e)),
        };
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
        verb = "Ask",
        target = "DuckDuckGo: {query}",
        description = "Get a direct, authoritative instant answer from DuckDuckGo for DEFINITIONAL, FACTUAL, or COMPUTATIONAL queries — e.g. 'what is X', 'define Y', unit/currency conversions, calculations, capitals, dates. Returns a clean encyclopedic abstract, dictionary definition, or direct answer with source, and never gets rate-limited. It does NOT search the open web: to find pages, people, companies, news, or anything not in a reference source, use `web_search` instead. When `kind` is `none` there was no instant answer — fall back to `web_search`.",
        read_only,
        external_content,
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
