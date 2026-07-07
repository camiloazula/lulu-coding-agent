use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, ToolResponse};
use model::Tool;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tool_macro::tool;
use web_search_core::{ResultLimitSlot, CONFIG_MAX_RESULTS};

mod html;
mod instant;

use html::parse_ddg_html;
use instant::{map_instant, DdgInstant};

#[cfg(test)]
use html::strip_tags;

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

/// Bound the whole `web_search` round-trip (connect + body) so a hung or
/// throttled `DuckDuckGo` endpoint can't wedge the tool — and the agent turn —
/// indefinitely (M14).
const WEB_SEARCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Hard ceiling on the HTML body we'll buffer. DDG Lite pages run well under
/// 1 MiB; this cap stops a malicious or runaway response from exhausting
/// memory while leaving generous headroom (M14). Enforced both via the
/// `Content-Length` fast-path and while streaming, so a missing or lying
/// length header still can't overshoot.
const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;

/// Minimum spacing between consecutive `DuckDuckGo` requests. Every `web_search`
/// call funnels through ONE FIFO worker that waits at least this long between
/// pops, so the agent can never burst DDG — bursting is the one thing that trips
/// its rate-based anomaly block (a single, spaced search is fine). Sequential by
/// design: queued searches run one at a time, never concurrently.
const MIN_REQUEST_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

type SearchResult = Result<ToolResponse<WebSearchData>, String>;

/// A queued search: the query, result cap, and a one-shot channel to hand the
/// answer back to the awaiting `web_search` caller.
struct SearchJob {
    query: String,
    max_results: usize,
    reply: oneshot::Sender<SearchResult>,
}

/// Cheap jitter (`0..max_ms`) without a `rand` dependency so spacing doesn't
/// march in perfect lockstep. Sub-second wall-clock nanos are random enough.
fn jitter_ms(max_ms: u64) -> u64 {
    if max_ms == 0 {
        return 0;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::from(d.subsec_nanos()));
    nanos % max_ms
}

/// The process-wide FIFO submission handle, lazily created with its worker task
/// on the first search. A single global queue means *all* DDG traffic from this
/// process is serialized and spaced, no matter how many searches the agent fires
/// or how many capability instances exist.
fn search_queue() -> &'static mpsc::UnboundedSender<SearchJob> {
    static QUEUE: std::sync::OnceLock<mpsc::UnboundedSender<SearchJob>> =
        std::sync::OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel::<SearchJob>();
        // Runs for the process lifetime. `web_search` always executes inside the
        // agent's tokio runtime, so `spawn` has a runtime to attach to.
        tokio::spawn(search_worker(rx));
        tx
    })
}

/// Build the shared `primp` client. We use `primp` (browser TLS impersonation)
/// rather than plain reqwest because `DuckDuckGo` fingerprints the TLS
/// `ClientHello`, not just the headers — every rustls-based request gets
/// challenged regardless of UA/Accept tricks. `ChromeV146` presents the exact
/// handshake DDG accepts, and `cookie_store(true)` lets the *persistent* client
/// carry DDG's cookies (consent / region / session) across searches so the
/// traffic reads as one continuous browser session.
fn build_client() -> Result<primp::Client, String> {
    primp::Client::builder()
        .impersonate(primp::Impersonate::ChromeV146)
        .cookie_store(true)
        .timeout(WEB_SEARCH_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

/// FIFO consumer: pop one job, wait out the remaining min-interval since the
/// previous request, run the (single in-flight) DDG fetch, and reply. Because
/// only this task ever touches DDG, requests are strictly one-at-a-time and at
/// least `MIN_REQUEST_INTERVAL` apart. The first request after an idle period
/// goes out immediately; only back-to-back searches pay the wait.
async fn search_worker(mut rx: mpsc::UnboundedReceiver<SearchJob>) {
    // One client for the whole session: this single task issues every DDG
    // request, so the persistent client's cookie jar + kept-alive TCP/TLS
    // connection make successive searches look like ONE browser session rather
    // than a brand-new cookieless client per request (a scraper tell).
    let client = match build_client() {
        Ok(c) => c,
        Err(e) => {
            // Without a client we can't search — drain the queue, answering each
            // job with the build error instead of leaving callers hanging.
            while let Some(job) = rx.recv().await {
                let _ = job.reply.send(Ok(ToolResponse::error(
                    "web_search failed",
                    format!("could not build HTTP client: {e}"),
                )));
            }
            return;
        }
    };

    let mut last_request: Option<std::time::Instant> = None;
    while let Some(job) = rx.recv().await {
        if let Some(prev) = last_request {
            let gap = MIN_REQUEST_INTERVAL + std::time::Duration::from_millis(jitter_ms(400));
            // `saturating_sub` → zero when the gap has already elapsed, and
            // sleeping a zero duration is an immediate no-op.
            tokio::time::sleep(gap.saturating_sub(prev.elapsed())).await;
        }
        last_request = Some(std::time::Instant::now());
        let result = run_search(&client, &job.query, job.max_results).await;
        // The caller may have gone away (turn cancelled) — dropping the reply is fine.
        let _ = job.reply.send(result);
    }
}

/// Submit a search to the FIFO worker and await its turn through the queue.
async fn enqueue_search(query: String, max_results: usize) -> SearchResult {
    let (reply, rx) = oneshot::channel();
    if search_queue()
        .send(SearchJob {
            query,
            max_results,
            reply,
        })
        .is_err()
    {
        return Ok(ToolResponse::error(
            "web_search failed",
            "search queue is unavailable",
        ));
    }
    rx.await.unwrap_or_else(|_| {
        Ok(ToolResponse::error(
            "web_search failed",
            "search worker stopped before replying",
        ))
    })
}

/// The actual `DuckDuckGo` fetch + parse — run ONLY by the FIFO `search_worker`,
/// so two of these can never overlap. Uses the shared session `client` to GET
/// the no-JS HTML endpoint, enforces the body-size cap, detects the
/// anomaly/block page, and parses results into the typed envelope.
async fn run_search(client: &primp::Client, query: &str, max_results: usize) -> SearchResult {
    let fail =
        |detail: String| -> SearchResult { Ok(ToolResponse::error("web_search failed", detail)) };

    let url = format!(
        "https://html.duckduckgo.com/html/?q={}",
        urlencoding::encode(query)
    );
    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(e) => return fail(format!("web_search failed: {e}")),
    };
    let html = match read_body_capped(resp).await {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => return fail(format!("web_search failed: {e}")),
    };

    if html.contains("anomaly-modal__title") || html.contains("anomaly.js") {
        // A block is a non-fatal caveat, not a hard error: the model should
        // retry/vary, so it's an `ok` envelope with empty results and the typed
        // `Blocked` note.
        return Ok(ToolResponse::ok(
            "web_search blocked by DuckDuckGo",
            WebSearchData {
                query: query.to_string(),
                results: Vec::new(),
                note: Some(WebSearchNote::Blocked),
            },
        ));
    }

    let results = parse_ddg_html(&html, max_results);

    // Zero-trust (M1): we only reach here once the HTTP fetch *succeeded*. An
    // empty list means the page came back but parse_ddg_html matched nothing —
    // almost always a DDG HTML-layout change that broke our scraper, not a
    // genuine "this topic doesn't exist." The typed `ParsedZeroResults` note
    // carries that so the model doesn't read a parser failure as evidence of
    // absence.
    let note = results
        .is_empty()
        .then_some(WebSearchNote::ParsedZeroResults);
    let summary = format!("DuckDuckGo: {} result(s) for \"{query}\"", results.len());
    let data = WebSearchData {
        query: query.to_string(),
        results: results
            .into_iter()
            .map(|(title, snippet, url)| WebSearchResult {
                title: title.trim().to_string(),
                snippet: snippet.trim().to_string(),
                url,
            })
            .collect(),
        note,
    };
    Ok(ToolResponse::ok(summary, data))
}

/// Read a response body with the size cap (M14): reject an over-large declared
/// `Content-Length` up front, then stream chunk-by-chunk and re-check the
/// running total so a missing or dishonest length header still can't overshoot.
async fn read_body_capped(mut resp: primp::Response) -> Result<Vec<u8>, String> {
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_BODY_BYTES as u64)
    {
        return Err("response exceeds size cap".to_string());
    }
    let mut body: Vec<u8> = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if body.len() + chunk.len() > MAX_BODY_BYTES {
                    return Err("response exceeds size cap".to_string());
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(body)
}

#[derive(Clone, Default)]
pub struct WebSearchDdgCapability {
    result_limit: ResultLimitSlot,
}

#[async_trait]
impl Capability for WebSearchDdgCapability {
    fn name(&self) -> &'static str {
        CAPABILITY_NAME
    }
    fn kind(&self) -> CapabilityKind {
        // One web-search backend per session — a future `capability-exa` etc.
        // would also be `Slot("web-search")` and the user picks one in
        // /capabilities.
        CapabilityKind::Slot("web-search")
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

#[cfg(test)]
mod tests;
