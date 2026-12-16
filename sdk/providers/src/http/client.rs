use std::time::Duration;

use keyed_http::same_host_redirects;

/// How long the TCP/TLS connect may take before we give up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Max idle gap between bytes on a streaming response: a safety net for a
/// connection that died without closing, not the policy for a quiet stream.
/// The stream watchdog (`agent::run::stream::stream_watch`) owns silence: its
/// default allowance reaches 600 s for a large prompt and a user may set more,
/// and a server that sends nothing while it reads the prompt must not be cut
/// by the transport before that budget is spent. So this sits well above the
/// longest default budget (`model::DEFAULT_HARD_LIMIT_SECS`). A budget set
/// beyond it is capped here, and with the watchdog off a stream silent this
/// long still ends as [`model::StreamErrorKind::Timeout`].
pub(crate) const STREAM_IDLE_TIMEOUT: Duration = Duration::from_mins(30);

/// Build the shared client with connect and idle-read timeouts. Streamed
/// completions deliberately have no wall-clock timeout. Redirects stay with
/// the host asked ([`same_host_redirects`], shared with the search clients).
pub(crate) fn build_client() -> reqwest::Client {
    build_client_with_idle(STREAM_IDLE_TIMEOUT)
}

/// [`build_client`] with an explicit idle-read timeout (the seam the tests
/// use to see what the timeout governs without waiting minutes).
pub(crate) fn build_client_with_idle(idle: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(idle)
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
