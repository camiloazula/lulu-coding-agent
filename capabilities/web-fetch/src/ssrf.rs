use std::net::IpAddr;
use std::time::Duration;

use capabilities_core::guard_paths::describe_findings;
use milo_guards::url as guard_url;

use super::fetch::FetchError;

/// DNS resolution has no bound of its own otherwise — `lookup_host` runs once
/// per redirect hop, so an unbounded resolver lookup can chew through the
/// overall fetch timeout budget on its own.
const DNS_TIMEOUT_SECS: u64 = 10;

/// Resolve a URL's host to concrete socket addresses and reject the fetch
/// if any resolved address is one that is refused. Returns the
/// validated addresses so the caller can pin the connection to them (so a
/// second, racing DNS answer can't redirect the socket). Works uniformly
/// for domain and IP-literal hosts.
pub(super) async fn resolve_and_validate(
    url: &url::Url,
) -> Result<Vec<std::net::SocketAddr>, FetchError> {
    let host = url.host_str().ok_or(FetchError::Blocked("no host"))?;
    let port = url
        .port_or_known_default()
        .ok_or(FetchError::Blocked("no port"))?;

    let addrs: Vec<std::net::SocketAddr> = match tokio::time::timeout(
        Duration::from_secs(DNS_TIMEOUT_SECS),
        tokio::net::lookup_host((host, port)),
    )
    .await
    {
        Ok(Ok(addrs)) => addrs.collect(),
        Ok(Err(error)) => return Err(FetchError::Transport(format!("dns: {error}"))),
        Err(_) => return Err(FetchError::Timeout(DNS_TIMEOUT_SECS)),
    };

    if addrs.is_empty() {
        return Err(FetchError::Blocked("dns returned no addresses"));
    }
    for addr in &addrs {
        if let Some(reason) = refusal(&addr.ip()) {
            return Err(FetchError::AddressRefused(format!(
                "{host} resolves to an address that is refused: {reason}"
            )));
        }
    }
    Ok(addrs)
}

pub(super) fn validate_url(url: &url::Url) -> Result<(), FetchError> {
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(FetchError::BadScheme(scheme.to_string()));
    }

    match url.host() {
        None => Err(FetchError::Blocked("no host")),
        Some(url::Host::Domain(domain)) => {
            // Block obvious local hostnames. No DNS resolution — DNS
            // hijacking that routes a public name to a private IP is
            // possible but defending against it costs more than it's
            // worth here.
            let host = domain.to_ascii_lowercase();
            #[expect(
                clippy::case_sensitive_file_extension_comparisons,
                reason = "the value is already lowercased, and these are hostname suffixes, not file extensions"
            )]
            if host == "localhost"
                || host.ends_with(".local")
                || host.ends_with(".internal")
                || host.ends_with(".localhost")
            {
                Err(FetchError::Blocked("local hostname"))
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv4(v4)) => match refusal(&IpAddr::V4(v4)) {
            Some(reason) => Err(FetchError::AddressRefused(format!(
                "the address is refused: {reason}"
            ))),
            None => Ok(()),
        },
        Some(url::Host::Ipv6(v6)) => match refusal(&IpAddr::V6(v6)) {
            Some(reason) => Err(FetchError::AddressRefused(format!(
                "the address is refused: {reason}"
            ))),
            None => Ok(()),
        },
    }
}

// Tests fetch from a server on the loopback interface, which the gate
// exists to refuse. The allowance exists only in test builds, lifts only
// the loopback rule, and is per thread: a `#[tokio::test]` runs its whole
// body on one thread, so a test that sets it cannot loosen the gate for
// the tests running beside it, which assert that loopback is refused.
#[cfg(test)]
thread_local! {
    pub(super) static ALLOW_LOOPBACK_FOR_TESTS: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// Why a connection to `ip` is refused, or `None` when it is not: the URL
/// guard's reason for the address (loopback, private, link-local, shared,
/// multicast and reserved ranges, the cloud metadata services, and an IPv4
/// address carried inside an IPv6 one), and one more range the guard answers
/// by the address inside: the well-known NAT64 prefix.
///
/// NAT64 is refused whatever it carries, because a translator carries the
/// address to the network behind it: a public-looking `64:ff9b::` address
/// reaches whatever that network holds.
fn refusal(ip: &IpAddr) -> Option<String> {
    #[cfg(test)]
    if ip.to_canonical().is_loopback() && ALLOW_LOOPBACK_FOR_TESTS.with(std::cell::Cell::get) {
        return None;
    }
    if matches!(ip, IpAddr::V6(v6) if v6.segments()[..6] == [0x64, 0xff9b, 0, 0, 0, 0]) {
        return Some(format!(
            "a NAT64 translator carries it to the network behind it ({ip})"
        ));
    }
    let assessment = guard_url::judge_address(&ip.to_string());
    (!assessment.is_safe()).then(|| describe_findings(assessment.findings()))
}
