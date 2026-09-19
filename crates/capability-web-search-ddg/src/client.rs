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

/// Build the shared `primp` client. We use `primp` (browser TLS impersonation)
/// rather than plain reqwest because `DuckDuckGo` fingerprints the TLS
/// `ClientHello`, not just the headers — every rustls-based request gets
/// challenged regardless of UA/Accept tricks. `ChromeV146` presents the exact
/// handshake DDG accepts, and `cookie_store(true)` lets the *persistent* client
/// carry DDG's cookies (consent / region / session) across searches so the
/// traffic reads as one continuous browser session.
pub(super) fn build_client() -> Result<primp::Client, String> {
    primp::Client::builder()
        .impersonate(primp::Impersonate::ChromeV146)
        .cookie_store(true)
        .timeout(WEB_SEARCH_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

/// Read a response body with the size cap (M14): reject an over-large declared
/// `Content-Length` up front, then stream chunk-by-chunk and re-check the
/// running total so a missing or dishonest length header still can't overshoot.
pub(super) async fn read_body_capped(mut resp: primp::Response) -> Result<Vec<u8>, String> {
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
