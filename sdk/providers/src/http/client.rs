use std::time::Duration;

use keyed_http::same_host_redirects;

/// How long the TCP/TLS connect may take before we give up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Max idle gap between bytes on a streaming response.
pub(super) const STREAM_IDLE_TIMEOUT: Duration = Duration::from_mins(2);

/// Build the shared client with connect and idle-read timeouts. Streamed
/// completions deliberately have no wall-clock timeout. Redirects stay with
/// the host asked ([`same_host_redirects`], shared with the search clients).
pub(crate) fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(STREAM_IDLE_TIMEOUT)
        .redirect(same_host_redirects())
        .build()
        // A TLS backend initialization failure is process-wide. Falling back
        // keeps local/offline providers available without panicking startup;
        // the fallback keeps the redirect policy (the default one would pass
        // `x-api-key` to any host), and only if even that cannot be built is
        // it the plain client, which a machine that fails here cannot build
        // either.
        .unwrap_or_else(|_| {
            reqwest::Client::builder()
                .redirect(same_host_redirects())
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
}
