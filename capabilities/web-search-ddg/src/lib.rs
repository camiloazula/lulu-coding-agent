use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

mod client;
mod html;
mod instant;
mod queue;
mod tools;

#[cfg(test)]
mod golden_schemas;

pub use tools::{register, WebSearchDdgCapability};

#[cfg(test)]
use capabilities_core::{Capability, ToolResponse};
#[cfg(test)]
use html::{parse_ddg_html, strip_tags};
#[cfg(test)]
use instant::{map_instant, DdgInstant};
#[cfg(test)]
use web_search_core::CONFIG_MAX_RESULTS;

const CAPABILITY_NAME: &str = "web-search-ddg";
/// The contract's range: the most `web_search` returns, whoever serves it.
const MAX_RESULTS: u64 = capabilities_core::WEB_SEARCH_RESULTS.max;

/// A single search result, now wrapped in the shared envelope instead of being
/// flattened into a free-prose list. Carries the `url` the parser previously
/// discarded, so the model can fetch a result directly.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "A single search result, now wrapped in the shared envelope instead of being\n\
                   flattened into a free-prose list. Carries the `url` the parser previously\n\
                   discarded, so the model can fetch a result directly."
)]
pub struct WebSearchResult {
    #[field(description = "The result's title.")]
    pub title: String,
    #[field(description = "The result's snippet.")]
    pub snippet: String,
    #[field(description = "The result's URL.")]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "A typed caveat on a non-fatal `web_search` outcome — the cases that used to\n\
                   be returned as bare prose strings. Distinguishing them lets the model branch\n\
                   (retry on a block, treat an empty parse as suspected scraper breakage rather\n\
                   than proof of absence) instead of pattern-matching English."
)]
pub enum WebSearchNote {
    #[schemars(
        description = "`DuckDuckGo` served its anomaly/CAPTCHA page (rate limit or temporary\n\
                       block). Not a result set — retry later or vary the query."
    )]
    Blocked,
    #[schemars(
        description = "The fetch succeeded but the parser matched zero result blocks — almost\n\
                       always a DDG HTML-layout change that broke the scraper, NOT proof the\n\
                       topic has no results."
    )]
    ParsedZeroResults,
}

/// Typed payload for the `web_search` tool. Replaces the former free-prose
/// result list; the non-fatal caveats are the structured [`WebSearchNote`].
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `web_search` tool. Replaces the former free-prose\n\
                   result list; the non-fatal caveats are the structured [`WebSearchNote`]."
)]
pub struct WebSearchData {
    #[field(description = "The query that was searched.")]
    pub query: String,
    #[field(description = "The search results.")]
    pub results: Vec<WebSearchResult>,
    #[field(
        description = "Set when the search returned with a caveat: a block, or a page that parsed to no results."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<WebSearchNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Which kind of instant answer `DuckDuckGo` returned, so the model can\n\
                   interpret the `answer` field — or know to fall back to `web_search`."
)]
pub enum InstantAnswerKind {
    #[schemars(
        description = "A direct answer — calculation, conversion, or hard fact (DDG `Answer`)."
    )]
    Answer,
    #[schemars(description = "An encyclopedic abstract, Wikipedia-style (DDG `AbstractText`).")]
    Abstract,
    #[schemars(description = "A dictionary definition (DDG `Definition`).")]
    Definition,
    #[schemars(
        description = "No instant answer for this query — the common case for people, niche\n\
                       topics, and general web queries. Use `web_search` instead."
    )]
    None,
}

/// Lean typed payload for the `instant_answer` tool: the single best instant
/// answer (direct answer / abstract / definition) plus its source. Deliberately
/// omits DDG's `RelatedTopics`/`Infobox` — for broader results use `web_search`.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Lean typed payload for the `instant_answer` tool: the single best instant\n\
                   answer (direct answer / abstract / definition) plus its source. Deliberately\n\
                   omits DDG's `RelatedTopics`/`Infobox` — for broader results use `web_search`."
)]
pub struct InstantAnswerData {
    #[field(description = "The query that was looked up.")]
    pub query: String,
    #[field(description = "The topic/heading DDG matched, when present.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub heading: String,
    #[field(description = "The instant-answer text. Empty when `kind == None`.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answer: String,
    #[field(
        description = "Which kind of answer `answer` holds (and the `none` fall-back signal)."
    )]
    pub kind: InstantAnswerKind,
    #[field(
        description = "Source name (e.g. \"Wikipedia\"), when the answer carries attribution."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[field(description = "Source URL, when present.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_url: String,
}

#[cfg(test)]
mod tests;
