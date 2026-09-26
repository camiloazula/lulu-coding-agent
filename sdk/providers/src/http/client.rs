use std::time::Duration;

/// How long the TCP/TLS connect may take before we give up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Max idle gap between bytes on a streaming response.
pub(super) const STREAM_IDLE_TIMEOUT: Duration = Duration::from_mins(2);

/// Build the shared client with connect and idle-read timeouts. Streamed
/// completions deliberately have no wall-clock timeout.
pub(crate) fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(STREAM_IDLE_TIMEOUT)
        .build()
        // A TLS backend initialization failure is process-wide. Falling back
        // keeps local/offline providers available without panicking startup.
        .unwrap_or_else(|_| reqwest::Client::new())
}
