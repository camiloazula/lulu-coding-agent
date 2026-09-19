use std::time::Duration;

use super::content::dispatch;
use super::ssrf::{resolve_and_validate, validate_url};

/// A successful fetch's results, threaded out of [`fetch`] so the tool handler
/// can build the typed envelope rather than a bare string.
pub(super) struct FetchOk {
    pub(super) content: String,
    pub(super) truncated: bool,
    pub(super) final_url: String,
    pub(super) content_type: String,
}

pub(super) const DEFAULT_MAX_CHARS: usize = 50_000;
const DEFAULT_TIMEOUT_SECS: u64 = 30;
const CONNECT_TIMEOUT_SECS: u64 = 10;

/// Hard ceiling on bytes we will download from a single fetch. Caps the
/// memory a hostile or runaway endpoint can make us buffer (H8). Generous
/// enough for real articles/docs; binary blobs are rejected by dispatch
/// anyway.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Max redirect hops we follow manually. We disable the client's automatic
/// redirect handling so every hop is re-validated against the SSRF rules
/// (C3); this bounds the chain.
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, thiserror::Error)]
pub(super) enum FetchError {
    #[error("invalid url: {0}")]
    InvalidUrl(String),
    #[error("scheme not allowed: only http/https accepted (got `{0}`)")]
    BadScheme(String),
    #[error("blocked: {0}")]
    Blocked(&'static str),
    #[error("http {status}: {body}")]
    Http { status: u16, body: String },
    #[error("transport: {0}")]
    Transport(String),
    #[error("timeout after {0}s")]
    Timeout(u64),
    #[error("unsupported content-type `{0}`; only text/html, text/plain, text/markdown, application/json are returned")]
    UnsupportedContentType(String),
}

/// Read a response body chunk by chunk, aborting as soon as the running total
/// passes [`MAX_BYTES`]. What has been read so far is dropped, not returned.
async fn read_body_capped(mut resp: primp::Response) -> Result<Vec<u8>, FetchError> {
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| FetchError::Transport(e.to_string()))?
    {
        if (body.len() + chunk.len()) as u64 > MAX_BYTES {
            return Err(FetchError::Blocked("response too large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(super) async fn fetch(raw_url: &str) -> Result<FetchOk, FetchError> {
    let mut current =
        url::Url::parse(raw_url).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
    let mut redirects = 0usize;

    loop {
        // Re-run the full SSRF gate on every hop. The literal-host checks
        // catch obvious local names/IPs; resolve_and_validate then resolves
        // DNS and rejects if any answer is a private/loopback address,
        // closing the rebinding gap. We pin the connection to exactly those
        // validated IPs so the socket can't be steered elsewhere between
        // our check and the connect.
        validate_url(&current)?;
        let addrs = resolve_and_validate(&current).await?;
        let host = current
            .host_str()
            .ok_or(FetchError::Blocked("no host"))?
            .to_string();

        let client = primp::Client::builder()
            .impersonate(primp::Impersonate::ChromeV146)
            // Disable automatic redirects so we re-validate each hop.
            .redirect(primp::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .read_timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|e| FetchError::Transport(e.to_string()))?;

        let send = client.get(current.as_str()).send();
        let resp = match tokio::time::timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS), send).await
        {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Err(FetchError::Transport(e.to_string())),
            Err(_) => return Err(FetchError::Timeout(DEFAULT_TIMEOUT_SECS)),
        };

        let status = resp.status();

        // Manual redirect: re-resolve the Location against the current URL
        // and loop so the next hop goes through the same SSRF gate.
        if status.is_redirection() {
            let location = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or(FetchError::Blocked("redirect without location"))?;
            let next = current
                .join(location)
                .map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
            redirects += 1;
            if redirects > MAX_REDIRECTS {
                return Err(FetchError::Blocked("too many redirects"));
            }
            current = next;
            continue;
        }

        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        // Reject before download if the server advertises an oversized body.
        if resp.content_length().is_some_and(|len| len > MAX_BYTES) {
            return Err(FetchError::Blocked("response too large"));
        }

        // Stream the body against a running total: Content-Length can be
        // absent (chunked) or lie, and buffering first would let the server
        // make us hold the whole oversized body before the check.
        let body_bytes = read_body_capped(resp).await?;

        if !status.is_success() {
            let body_preview = String::from_utf8_lossy(&body_bytes);
            let snip: String = body_preview.chars().take(400).collect();
            return Err(FetchError::Http {
                status: status.as_u16(),
                body: snip,
            });
        }

        let (content, truncated) = dispatch(&content_type, &body_bytes)?;
        return Ok(FetchOk {
            content,
            truncated,
            final_url: current.to_string(),
            content_type,
        });
    }
}
