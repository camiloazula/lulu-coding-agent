use std::time::Duration;

use super::error::REDIRECT_REFUSED;

/// How long the TCP/TLS connect may take before we give up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Max idle gap between bytes on a streaming response.
pub(super) const STREAM_IDLE_TIMEOUT: Duration = Duration::from_mins(2);

/// How many redirects a request follows before it is given up.
const MAX_REDIRECTS: usize = 10;

/// Whether a redirect from `from` to `to` stays with the server that was
/// asked: the same host AND port, and never from `https` down to plain `http`.
/// The one move to another port is the upgrade of the same host from `http` on
/// 80 to `https` on 443. A local server that redirects `localhost:8080` to
/// `localhost:9090` is therefore not followed: another port is another
/// service, and a key in a header (`x-api-key`) would go to it.
fn stays_with_the_host(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    if from.host() != to.host() {
        return false;
    }
    let (from_port, to_port) = (from.port_or_known_default(), to.port_or_known_default());
    let upgrade = from.scheme() == "http"
        && to.scheme() == "https"
        && from_port == Some(80)
        && to_port == Some(443);
    upgrade || (from.scheme() == to.scheme() && from_port == to_port)
}

/// A redirect is followed only while it stays with the host that was asked.
/// The credential travels in a header (`x-api-key`, `authorization`) and the
/// default policy keeps `x-api-key` across hosts, so a server could otherwise
/// pass a key on to any address it names. A refused redirect is an error.
fn same_host_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let first = attempt.previous().first().cloned();
        if attempt.previous().len() >= MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if first
            .as_ref()
            .is_some_and(|first| !stays_with_the_host(first, attempt.url()))
        {
            attempt.error(REDIRECT_REFUSED)
        } else {
            attempt.follow()
        }
    })
}

/// Build the shared client with connect and idle-read timeouts. Streamed
/// completions deliberately have no wall-clock timeout. Redirects stay with
/// the host asked ([`same_host_redirects`]).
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

#[cfg(test)]
mod tests {
    use super::stays_with_the_host;

    fn url(text: &str) -> reqwest::Url {
        reqwest::Url::parse(text).unwrap()
    }

    #[test]
    fn a_redirect_stays_with_the_host_and_port_it_asked() {
        let asked = url("http://models.example.com/v1/models");
        assert!(stays_with_the_host(
            &asked,
            &url("http://MODELS.example.com/elsewhere?x=1")
        ));
        assert!(stays_with_the_host(
            &asked,
            &url("http://models.example.com:80/v1/models")
        ));
        // Up to https on the default ports is fine; the host is the same.
        assert!(stays_with_the_host(
            &asked,
            &url("https://models.example.com/v1/models")
        ));
        // Another host, a sibling name or a bare IP is another server.
        for other in [
            "http://evil.example.net/v1/models",
            "http://example.com/v1/models",
            "http://93.184.216.34/v1/models",
        ] {
            assert!(!stays_with_the_host(&asked, &url(other)), "{other}");
        }
        // The same host on another port is another service.
        for other in [
            "http://models.example.com:8080/v1/models",
            "https://models.example.com:8443/v1/models",
        ] {
            assert!(!stays_with_the_host(&asked, &url(other)), "{other}");
        }
        assert!(!stays_with_the_host(
            &url("https://models.example.com/v1/models"),
            &url("https://models.example.com:8443/v1/models")
        ));
        assert!(stays_with_the_host(
            &url("https://models.example.com:8443/a"),
            &url("https://models.example.com:8443/b")
        ));
        // A local server keeps working on its own port only.
        assert!(stays_with_the_host(
            &url("http://localhost:11434/v1/models"),
            &url("http://localhost:11434/v1/other")
        ));
        assert!(!stays_with_the_host(
            &url("http://localhost:11434/v1/models"),
            &url("http://localhost:9090/v1/models")
        ));
        // An upgrade is only from the default port to the default port.
        assert!(!stays_with_the_host(
            &url("http://models.example.com:8080/v1"),
            &url("https://models.example.com/v1")
        ));
        // Down to plain http is a downgrade, even on the same host.
        assert!(!stays_with_the_host(
            &url("https://models.example.com/v1/models"),
            &url("http://models.example.com/v1/models")
        ));
    }
}
