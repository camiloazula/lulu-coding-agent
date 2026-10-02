use std::time::Duration;

use model::ModelError;
use reqwest::header::HeaderMap;

use super::error::{
    classify_http_error, is_context_overflow, is_out_of_memory, is_permanent_request_error,
    is_transient_overload, request_error, retry_after_secs,
};

const MAX_ATTEMPTS: usize = 3;

/// Send the initial request with bounded retry/backoff. Streaming bodies are
/// never replayed once consumption has begun.
pub(crate) async fn send_with_retry<F, Fut>(mut send: F) -> Result<reqwest::Response, ModelError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    let mut attempt = 0;
    loop {
        attempt += 1;
        match send().await {
            Ok(response) => {
                let status = response.status().as_u16();
                if status < 400 {
                    return Ok(response);
                }
                let headers = response.headers().clone();
                let body = response.text().await.unwrap_or_default();
                // Order matters. An explicit "model is loading" / "no slot
                // available" is transient even when the server dresses it as a
                // 4xx, so it wins; a deterministic request-shape or auth
                // rejection is permanent even when dressed as a 5xx, so it
                // short-circuits the status rule below it.
                let retryable = if is_out_of_memory(status, &body) || is_context_overflow(&body) {
                    // Neither shakes off by resending the same bytes moments later.
                    false
                } else if is_transient_overload(&body) {
                    true
                } else if is_permanent_request_error(status, &body) {
                    false
                } else {
                    status == 429 || (500..=599).contains(&status)
                };
                if retryable && attempt < MAX_ATTEMPTS {
                    tokio::time::sleep(retry_wait(status, &headers, attempt)).await;
                    continue;
                }
                return Err(classify_http_error(status, &headers, &body));
            }
            Err(error) => {
                // A connect failure is worth retrying: nothing was sent, and a
                // local server may still be coming up. A TIMEOUT is not retried
                // — the request reached a server that then went quiet for the
                // full read timeout (2 minutes), and re-sending it just pays
                // that again. Retrying it up to MAX_ATTEMPTS turned one stalled
                // endpoint into ~6 minutes of silence before the user saw
                // anything.
                if attempt < MAX_ATTEMPTS && error.is_connect() {
                    tokio::time::sleep(backoff(attempt)).await;
                    continue;
                }
                return Err(request_error(error));
            }
        }
    }
}

pub(crate) async fn ensure_success(
    response: reqwest::Response,
) -> Result<reqwest::Response, ModelError> {
    let status = response.status().as_u16();
    if status >= 400 {
        let headers = response.headers().clone();
        let body = response.text().await.unwrap_or_default();
        return Err(classify_http_error(status, &headers, &body));
    }
    Ok(response)
}

/// How long to wait before re-sending.
///
/// `Retry-After` is honored ONLY for 429, where it is the server stating its
/// rate-limit window. Applying it to every retryable status meant a 5xx — or a
/// reverse proxy in front of one — carrying `Retry-After: 60` slept the 60s clamp
/// on each attempt: two minutes of dead air where the exponential backoff would
/// have taken 1.5s total.
pub(super) fn retry_wait(status: u16, headers: &HeaderMap, attempt: usize) -> Duration {
    if status == 429 {
        if let Some(secs) = retry_after_secs(headers) {
            return Duration::from_secs(secs);
        }
    }
    backoff(attempt)
}

fn backoff(attempt: usize) -> Duration {
    let duration = Duration::from_millis(500) * 2u32.saturating_pow(attempt as u32 - 1);
    duration.min(Duration::from_secs(8))
}
