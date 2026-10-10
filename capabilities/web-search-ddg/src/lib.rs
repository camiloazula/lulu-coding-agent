use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
const MAX_RESULTS: u64 = 50;

/// A single search result, now wrapped in the shared envelope instead of being
/// flattened into a free-prose list. Carries the `url` the parser previously
/// discarded, so the model can fetch a result directly.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WebSearchResult {
    pub title: String,
    pub snippet: String,
    pub url: String,
}

/// A typed caveat on a non-fatal `web_search` outcome — the cases that used to
/// be returned as bare prose strings. Distinguishing them lets the model branch
/// (retry on a block, treat an empty parse as suspected scraper breakage rather
/// than proof of absence) instead of pattern-matching English.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebSearchNote {
    /// `DuckDuckGo` served its anomaly/CAPTCHA page (rate limit or temporary
    /// block). Not a result set — retry later or vary the query.
    Blocked,
    /// The fetch succeeded but the parser matched zero result blocks — almost
    /// always a DDG HTML-layout change that broke the scraper, NOT proof the
    /// topic has no results.
    ParsedZeroResults,
}

/// Typed payload for the `web_search` tool. Replaces the former free-prose
/// result list; the non-fatal caveats are the structured [`WebSearchNote`].
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WebSearchData {
    pub query: String,
    pub results: Vec<WebSearchResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<WebSearchNote>,
}

/// Which kind of instant answer `DuckDuckGo` returned, so the model can
/// interpret the `answer` field — or know to fall back to `web_search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstantAnswerKind {
    /// A direct answer — calculation, conversion, or hard fact (DDG `Answer`).
    Answer,
    /// An encyclopedic abstract, Wikipedia-style (DDG `AbstractText`).
    Abstract,
    /// A dictionary definition (DDG `Definition`).
    Definition,
    /// No instant answer for this query — the common case for people, niche
    /// topics, and general web queries. Use `web_search` instead.
    None,
}

/// Lean typed payload for the `instant_answer` tool: the single best instant
/// answer (direct answer / abstract / definition) plus its source. Deliberately
/// omits DDG's `RelatedTopics`/`Infobox` — for broader results use `web_search`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InstantAnswerData {
    pub query: String,
    /// The topic/heading DDG matched, when present.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub heading: String,
    /// The instant-answer text. Empty when `kind == None`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answer: String,
    /// Which kind of answer `answer` holds (and the `none` fall-back signal).
    pub kind: InstantAnswerKind,
    /// Source name (e.g. "Wikipedia"), when the answer carries attribution.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// Source URL, when present.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_url: String,
}

#[cfg(test)]
mod tests;
