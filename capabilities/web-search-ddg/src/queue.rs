use capabilities_core::ToolResponse;
use tokio::sync::{mpsc, oneshot};

use super::client::{build_client, read_body_capped};
use super::html::parse_ddg_html;
use super::{WebSearchData, WebSearchNote, WebSearchResult};

/// Minimum spacing between consecutive `DuckDuckGo` requests. Every
/// `web_search` call funnels through ONE FIFO worker that waits at least this
/// long between pops, so the agent can never burst DDG — bursting is the one
/// thing that trips its rate-based anomaly block (a single, spaced search is
/// fine). Sequential by design: queued searches run one at a time, never
/// concurrently.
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
pub(super) async fn enqueue_search(query: String, max_results: usize) -> SearchResult {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The spacing jitter stays inside its bound and a zero bound is no
    /// jitter, so back-to-back searches are never spaced less than the
    /// minimum interval nor by a runaway amount.
    #[test]
    fn jitter_is_bounded() {
        assert_eq!(jitter_ms(0), 0);
        for _ in 0..50 {
            assert!(jitter_ms(400) < 400);
        }
    }
}
